//! Co-op over Epic Online Services instead of Steam: the room, its code and the
//! packets of the game. Players sign in with their computer, not an account, so
//! it also works for someone whose Steam is offline.

mod api;
mod parts;
pub(crate) mod voice;

use crate::online::{Call, Refusal, SteamId};
use crate::{CStr, Ptr, Text, console::log, room, steam};
use api::*;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::CString;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, Once, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

const LIBRARY: &str = "EOSSDK-Win32-Shipping.dll";
const SETTINGS: &str = "settings.txt";
// Makes a code a valid lobby id, and keeps versions of the mod apart.
const LOBBY_PREFIX: &str = "infra_mp_2_";
const LOBBY: SteamId = 1;
const KEY_NAME: &str = "infra_mp_name";
const NAME_LENGTH: usize = 32;
const RETRY: Duration = Duration::from_secs(20);
const UPDATE_RETRY: Duration = Duration::from_secs(2);
// More than this means that nobody is reading.
const BACKLOG: usize = 4096;

#[derive(Clone, Copy)]
struct Handles {
    api: Api,
    platform: usize,
    connect: usize,
    lobby: usize,
    p2p: usize,
    // Epic's own voice chat, and the sound of it.
    voice: usize,
    audio: usize,
    thread: ThreadId,
}

#[derive(Clone, Copy, PartialEq)]
enum Sign {
    Out,
    Busy,
    In(usize),
}

struct State {
    sign: Sign,
    // When to sign in again after it did not work.
    again: Option<Instant>,
    trouble: Code,
    users: HashMap<SteamId, usize>,
    calls: u64,
    answers: HashMap<u64, Code>,
    // The last call that asked for a voice room, too.
    attempt: Option<voice::Attempt>,
    // The room's lobby, and what it should say.
    lobby: Option<CString>,
    wanted: BTreeMap<CString, CString>,
    changed: bool,
    updating: bool,
    update_after: Option<Instant>,
    // Packets by channel, and those another thread wants to send.
    inbox: HashMap<u8, VecDeque<(SteamId, Vec<u8>)>>,
    joiners: HashMap<(SteamId, u8), parts::Joiner>,
    outbox: Vec<(SteamId, u8, i32, Vec<u8>)>,
    sent: u16,
}

static HANDLES: OnceLock<Handles> = OnceLock::new();
static STATE: Mutex<Option<State>> = Mutex::new(None);

// Never held during a call that may answer at once.
fn with<T>(run: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE
        .lock()
        .ok()
        .and_then(|mut state| state.as_mut().map(run))
}

fn handles() -> Option<&'static Handles> {
    HANDLES.get()
}

fn me() -> Option<User> {
    with(|state| match state.sign {
        Sign::In(user) => Some(user as User),
        _ => None,
    })
    .flatten()
}

fn describe(code: Code) -> String {
    let text = handles().map(|h| unsafe { (h.api.result_text)(code) });
    match text {
        Some(text) if !text.is_null() => unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned(),
        _ => code.to_string(),
    }
}

// The library and the settings sit in a folder next to the plugin.
fn folder() -> Option<PathBuf> {
    Some(crate::plugin_folder()?.join("infra_mp_epic"))
}

#[derive(Debug, PartialEq)]
struct Settings {
    product: CString,
    sandbox: CString,
    deployment: CString,
    client: CString,
    secret: CString,
}

fn read_settings(text: &str) -> Result<Settings, String> {
    let get = |wanted: &str| {
        text.trim_start_matches('\u{feff}')
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
            .and_then(|value| CString::new(value).ok())
            .ok_or_else(|| format!("{wanted} is not filled in"))
    };
    Ok(Settings {
        product: get("ProductId")?,
        sandbox: get("SandboxId")?,
        deployment: get("DeploymentId")?,
        client: get("ClientId")?,
        secret: get("ClientSecret")?,
    })
}

fn open() -> Result<Handles, String> {
    let folder = folder().ok_or("the plugin folder was not found")?;
    let settings = folder.join(SETTINGS);
    let text = std::fs::read_to_string(&settings)
        .map_err(|_| format!("{} is missing", settings.display()))?;
    let settings = read_settings(&text).map_err(|why| format!("{why} in {SETTINGS}"))?;
    let library = folder.join(LIBRARY);
    if !library.is_file() {
        return Err(format!("{} is missing", library.display()));
    }
    let api = Api::load(&library)?;
    let options = Initialize {
        version: 4,
        memory: [null_mut(); 3],
        product: c"INFRA Multiplayer".as_ptr(),
        product_version: c"1.0".as_ptr(),
        reserved: [null_mut(); 3],
    };
    let result = unsafe { (api.initialize)(&raw const options) };
    if result != SUCCESS {
        return Err(format!("the Epic library did not start ({result})"));
    }
    let sound = voice::sound_library();
    let windows = voice::windows(sound.as_ref());
    let with_voice = voice::options(&windows);
    let mut options = Platform {
        version: 14,
        reserved: null_mut(),
        product: settings.product.as_ptr(),
        sandbox: settings.sandbox.as_ptr(),
        client: settings.client.as_ptr(),
        secret: settings.secret.as_ptr(),
        is_server: 0,
        encryption_key: null(),
        country: null(),
        locale: null(),
        deployment: settings.deployment.as_ptr(),
        flags: NO_OVERLAY,
        cache: null(),
        tick_budget: 0,
        voice: if sound.is_some() {
            &raw const with_voice
        } else {
            null()
        },
        rest: [null_mut(); 3],
    };
    let mut platform = unsafe { (api.create_platform)(&raw const options) };
    if platform.is_null() && sound.is_some() {
        options.voice = null();
        platform = unsafe { (api.create_platform)(&raw const options) };
    }
    if platform.is_null() {
        return Err(format!("Epic did not accept the values in {SETTINGS}"));
    }
    unsafe {
        let voice = (api.voice)(platform);
        let audio = if voice.is_null() {
            null_mut()
        } else {
            (api.audio)(voice)
        };
        Ok(Handles {
            api,
            platform: platform as usize,
            connect: (api.connect)(platform) as usize,
            lobby: (api.lobby)(platform) as usize,
            p2p: (api.p2p)(platform) as usize,
            voice: voice as usize,
            audio: audio as usize,
            thread: std::thread::current().id(),
        })
    }
}

// Gets everything ready the first time. The library stays loaded from then on.
pub(crate) fn start() -> Result<(), String> {
    if HANDLES.get().is_none() {
        let handles = open()?;
        if let Ok(mut state) = STATE.lock() {
            *state = Some(State {
                sign: Sign::Out,
                again: None,
                trouble: SUCCESS,
                users: HashMap::new(),
                calls: 0,
                answers: HashMap::new(),
                attempt: None,
                lobby: None,
                wanted: BTreeMap::new(),
                changed: false,
                updating: false,
                update_after: None,
                inbox: HashMap::new(),
                joiners: HashMap::new(),
                outbox: Vec::new(),
                sent: 0,
            });
        }
        let _ = HANDLES.set(handles);
        let options = VersionOnly { version: 1 };
        unsafe {
            (handles.api.on_expiry)(
                handles.connect as Ptr,
                &raw const options,
                null_mut(),
                expiring,
            );
        }
    }
    if with(|state| state.sign == Sign::Out) == Some(true) {
        sign_in();
    }
    Ok(())
}

fn sign_in() {
    let Some(h) = handles() else { return };
    with(|state| {
        state.sign = Sign::Busy;
        state.again = None;
    });
    // Epic knows a player by the id that the computer keeps. A second game on the
    // same computer needs another one, or the two could not meet in a room. The
    // first game stays signed in with the old id.
    static ONCE: Once = Once::new();
    let mut second = false;
    ONCE.call_once(|| second = another_game_signed_in());
    if second {
        log("epic: second game on this computer, signing in as another player");
        let options = VersionOnly { version: 1 };
        unsafe {
            (h.api.delete_device)(
                h.connect as Ptr,
                &raw const options,
                null_mut(),
                device_forgotten,
            );
        }
    } else {
        create_device();
    }
}

// Whether another running game has used Epic. This one counts from now on.
fn another_game_signed_in() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexA(security: Ptr, owned: i32, name: Text) -> Ptr;
    }
    const ALREADY_EXISTS: i32 = 183;
    // Windows closes it together with the game.
    let mutex = unsafe { CreateMutexA(null_mut(), 0, c"infra_mp_epic".as_ptr()) };
    let error = std::io::Error::last_os_error().raw_os_error();
    !mutex.is_null() && error == Some(ALREADY_EXISTS)
}

unsafe extern "system" fn device_forgotten(_: *const Answer) {
    create_device();
}

fn create_device() {
    let Some(h) = handles() else { return };
    let options = One {
        version: 1,
        value: c"PC".as_ptr(),
    };
    unsafe {
        (h.api.create_device)(
            h.connect as Ptr,
            &raw const options,
            null_mut(),
            device_ready,
        );
    }
}

fn sign_in_failed(code: Code) {
    let news = with(|state| {
        state.sign = Sign::Out;
        state.again = Some(Instant::now() + RETRY);
        std::mem::replace(&mut state.trouble, code) != code
    });
    if news == Some(true) {
        log(&format!(
            "epic: signing in did not work: {}",
            describe(code)
        ));
    }
}

unsafe extern "system" fn device_ready(answer: *const Answer) {
    let code = unsafe { (*answer).result };
    // The computer keeps its id from one time to the next.
    if code == SUCCESS || code == DUPLICATE {
        login();
    } else {
        sign_in_failed(code);
    }
}

fn my_name() -> CString {
    let name = steam::me().map(steam::name).unwrap_or_default();
    let mut short = String::new();
    for letter in name.chars().filter(|&letter| letter != '\0') {
        if short.len() + letter.len_utf8() > NAME_LENGTH {
            break;
        }
        short.push(letter);
    }
    if short.is_empty() {
        short.push_str("Player");
    }
    CString::new(short).unwrap_or_default()
}

fn login() {
    let Some(h) = handles() else { return };
    let name = my_name();
    let credentials = Credentials {
        version: 1,
        token: null(),
        kind: DEVICE_ID,
    };
    let info = LoginInfo {
        version: 1,
        name: name.as_ptr(),
        nsa_token: null(),
    };
    let options = Two {
        version: 2,
        first: &raw const credentials,
        second: &raw const info,
    };
    unsafe { (h.api.login)(h.connect as Ptr, &raw const options, null_mut(), logged_in) };
}

unsafe extern "system" fn logged_in(answer: *const Answer) {
    let answer = unsafe { &*answer };
    match (answer.result, handles()) {
        (SUCCESS, _) => signed_in(answer.subject),
        // The first time on this computer.
        (INVALID_USER, Some(h)) => {
            let options = One {
                version: 1,
                value: answer.continuance,
            };
            unsafe {
                (h.api.create_user)(h.connect as Ptr, &raw const options, null_mut(), user_ready);
            }
        }
        (code, _) => sign_in_failed(code),
    }
}

unsafe extern "system" fn user_ready(answer: *const Answer) {
    let answer = unsafe { &*answer };
    if answer.result == SUCCESS {
        signed_in(answer.subject);
    } else {
        sign_in_failed(answer.result);
    }
}

fn signed_in(user: User) {
    let Some(h) = handles() else { return };
    remember(user);
    let first = with(|state| {
        state.trouble = SUCCESS;
        !matches!(
            std::mem::replace(&mut state.sign, Sign::In(user as usize)),
            Sign::In(_)
        )
    });
    if first == Some(true) {
        let socket = socket();
        let options = Two {
            version: 1,
            first: user,
            second: &raw const socket,
        };
        // Asking twice does no harm, a request is only ever accepted.
        unsafe { (h.api.on_request)(h.p2p as Ptr, &raw const options, null_mut(), asked) };
        log("epic: ready, rooms and packets now go through Epic");
    }
}

// The sign-in lasts an hour. Renewing it does not interrupt anything.
unsafe extern "system" fn expiring(_: *const Answer) {
    login();
}

fn socket() -> Socket {
    let mut name = [0; 33];
    for (to, from) in name.iter_mut().zip(*b"INFRAMP") {
        *to = from as i8;
    }
    Socket { version: 1, name }
}

// The engine knows players by their Steam number, so everyone gets one that
// follows from their Epic id. Both computers arrive at the same.
fn number(id: &[u8]) -> SteamId {
    const INDIVIDUAL: u64 = 0x0110_0001_0000_0000;
    let hash = id.iter().fold(0xCBF2_9CE4_8422_2325u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    });
    INDIVIDUAL | u64::from(((hash >> 32) ^ hash) as u32).max(1)
}

fn remember(user: User) -> Option<SteamId> {
    let h = handles()?;
    if user.is_null() {
        return None;
    }
    let known = with(|state| {
        let mut users = state.users.iter();
        users.find(|&(_, &u)| u == user as usize).map(|(&id, _)| id)
    });
    if let Some(Some(id)) = known {
        return Some(id);
    }
    let mut text = [0i8; 64];
    let mut size = text.len() as i32;
    if unsafe { (h.api.user_text)(user, text.as_mut_ptr(), &raw mut size) } != SUCCESS {
        return None;
    }
    let id = number(unsafe { CStr::from_ptr(text.as_ptr()) }.to_bytes());
    with(|state| state.users.insert(id, user as usize));
    Some(id)
}

fn user(id: SteamId) -> Option<User> {
    with(|state| state.users.get(&id).map(|&user| user as User)).flatten()
}

pub(crate) fn my_id() -> Option<SteamId> {
    remember(me()?)
}

pub(crate) fn available() -> bool {
    me().is_some()
}

pub(crate) fn signing_in() -> bool {
    with(|state| state.sign == Sign::Busy) == Some(true)
}

fn next_call() -> u64 {
    with(|state| {
        state.calls += 1;
        state.calls
    })
    .unwrap_or(0)
}

fn lobby_id(code: &str) -> CString {
    CString::new(format!("{LOBBY_PREFIX}{code}")).unwrap_or_default()
}

pub(crate) fn create_lobby(members: u32, code: &str) -> Option<Call> {
    enter(code, Some(members))
}

pub(crate) fn join_lobby(code: &str) -> Option<Call> {
    enter(code, None)
}

fn enter(code: &str, members: Option<u32>) -> Option<Call> {
    let (h, _) = (handles()?, me()?);
    leave_lobby();
    let attempt = voice::Attempt {
        call: next_call(),
        lobby: lobby_id(code),
        members,
    };
    let with_voice = h.audio != 0 && voice::possible();
    if with_voice {
        with(|state| state.attempt = Some(attempt.clone()));
    }
    ask(&attempt, with_voice);
    Some(Call(attempt.call))
}

fn ask(attempt: &voice::Attempt, with_voice: bool) {
    let (Some(h), Some(me)) = (handles(), me()) else {
        return;
    };
    let by_hand = voice::by_hand();
    let voice_options = if with_voice {
        voice::leave_voices_alone();
        &raw const by_hand
    } else {
        null()
    };
    // Without it, the voice room of somebody else's lobby is left alone.
    let voice_join = i32::from(!with_voice);
    let (lobby, data) = (attempt.lobby.as_ptr(), attempt.call as usize as Ptr);
    if let Some(members) = attempt.members {
        let options = CreateLobby {
            version: 10,
            me,
            members,
            permission: 0,
            presence: 0,
            invites: 0,
            bucket: c"infra_mp".as_ptr(),
            no_host_migration: 1,
            voice: i32::from(with_voice),
            voice_options,
            lobby,
            join_by_id: 1,
            rejoin_needs_invite: 0,
            platforms: null(),
            platform_count: 0,
            no_crossplay: 0,
            voice_join: 0,
        };
        unsafe { (h.api.create_lobby)(h.lobby as Ptr, &raw const options, data, inside) };
    } else {
        let options = JoinLobby {
            version: 3,
            lobby,
            me,
            presence: 0,
            voice_options,
            no_crossplay: 0,
            voice_join,
        };
        unsafe { (h.api.join_lobby)(h.lobby as Ptr, &raw const options, data, inside) };
    }
}

unsafe extern "system" fn inside(answer: *const Answer) {
    let answer = unsafe { &*answer };
    let call = answer.data as usize as u64;
    if let Some(attempt) = voice::again(call, answer.result) {
        voice::refused(answer.result);
        return ask(&attempt, false);
    }
    if answer.result != SUCCESS {
        log(&format!("epic: {}", describe(answer.result)));
    }
    let lobby = (answer.result == SUCCESS && !answer.subject.is_null())
        .then(|| unsafe { CStr::from_ptr(answer.subject.cast()) }.to_owned());
    with(|state| {
        state.answers.insert(call, answer.result);
        if lobby.is_some() {
            state.lobby.clone_from(&lobby);
            state.wanted.clear();
            // Says who has come in.
            state.changed = true;
        }
    });
    if let Some(lobby) = lobby {
        voice::enter(&lobby);
    }
}

pub(crate) fn entered(call: Call) -> Option<Result<SteamId, Refusal>> {
    let code = with(|state| state.answers.remove(&call.0)).flatten()?;
    Some(match code {
        SUCCESS => Ok(LOBBY),
        NOT_FOUND => Err(Refusal::Missing),
        ALREADY_IN_LOBBY => Err(Refusal::SameAccount),
        _ => Err(Refusal::Failed),
    })
}

unsafe extern "system" fn ignored(_: *const Answer) {}

pub(crate) fn leave_lobby() {
    let left = with(|state| {
        state.wanted.clear();
        state.changed = false;
        state.inbox.clear();
        state.joiners.clear();
        state.lobby.clone()
    });
    let (Some(h), Some(me), Some(Some(lobby))) = (handles(), me(), left) else {
        return;
    };
    voice::leave();
    let hosting = owner() == my_id();
    for other in members().into_iter().filter(|&id| Some(id) != my_id()) {
        close(other);
    }
    with(|state| state.lobby = None);
    let options = Two {
        version: 1,
        first: me,
        second: lobby.as_ptr(),
    };
    // Without its host a room is of no use.
    let leave = if hosting {
        h.api.destroy_lobby
    } else {
        h.api.leave_lobby
    };
    unsafe { leave(h.lobby as Ptr, &raw const options, null_mut(), ignored) };
}

// The library's copy of what the lobby looks like now.
fn details<T>(read: impl FnOnce(&Api, Ptr) -> T) -> Option<T> {
    let (h, me) = (handles()?, me()?);
    let lobby = with(|state| state.lobby.clone()).flatten()?;
    let options = Two {
        version: 1,
        first: lobby.as_ptr(),
        second: me,
    };
    let mut details = null_mut();
    let result = unsafe { (h.api.details)(h.lobby as Ptr, &raw const options, &raw mut details) };
    if result != SUCCESS || details.is_null() {
        return None;
    }
    let value = read(&h.api, details);
    unsafe { (h.api.free_details)(details) };
    Some(value)
}

pub(crate) fn members() -> Vec<SteamId> {
    let users = details(|api, details| unsafe {
        let count = (api.member_count)(details, &VersionOnly { version: 1 });
        (0..count)
            .map(|value| (api.member)(details, &One { version: 1, value }))
            .collect::<Vec<_>>()
    });
    users.into_iter().flatten().filter_map(remember).collect()
}

pub(crate) fn owner() -> Option<SteamId> {
    remember(details(|api, details| unsafe {
        (api.owner)(details, &VersionOnly { version: 1 })
    })?)
}

unsafe fn attribute_text(api: &Api, code: Code, attribute: *mut Attribute) -> String {
    if code != SUCCESS || attribute.is_null() {
        return String::new();
    }
    unsafe {
        let data = (*attribute).data;
        let text =
            if data.is_null() || (*data).kind != TEXT_ATTRIBUTE || (*data).value.text.is_null() {
                String::new()
            } else {
                CStr::from_ptr((*data).value.text)
                    .to_string_lossy()
                    .into_owned()
            };
        (api.free_attribute)(attribute);
        text
    }
}

pub(crate) fn data(key: &CStr) -> String {
    details(|api, details| unsafe {
        let options = One {
            version: 1,
            value: key.as_ptr(),
        };
        let mut attribute = null_mut();
        let code = (api.attribute)(details, &raw const options, &raw mut attribute);
        attribute_text(api, code, attribute)
    })
    .unwrap_or_default()
}

pub(crate) fn name(who: SteamId) -> String {
    let key = CString::new(KEY_NAME).unwrap_or_default();
    let name = user(who).and_then(|user| {
        details(|api, details| unsafe {
            let options = Two {
                version: 1,
                first: user,
                second: key.as_ptr(),
            };
            let mut attribute = null_mut();
            let code = (api.member_attribute)(details, &raw const options, &raw mut attribute);
            attribute_text(api, code, attribute)
        })
    });
    match name {
        Some(name) if !name.is_empty() => name,
        // It takes a moment for the name to come through.
        _ if my_id() == Some(who) => my_name().to_string_lossy().into_owned(),
        _ => "Player".into(),
    }
}

pub(crate) fn set_data(key: &CStr, value: &str) {
    let Ok(value) = CString::new(value) else {
        return;
    };
    with(|state| {
        if state.wanted.get(key) != Some(&value) {
            state.wanted.insert(key.to_owned(), value);
            state.changed = true;
        }
    });
}

// Epic limits how often a lobby may change, so everything goes in one update,
// and the next waits for its answer.
fn update_lobby() {
    let due = with(|state| {
        let wait = state.update_after.is_some_and(|at| Instant::now() < at);
        if !state.changed || state.updating || wait {
            return None;
        }
        let lobby = state.lobby.clone()?;
        state.changed = false;
        state.updating = true;
        Some((lobby, state.wanted.clone()))
    });
    let (Some(Some((lobby, wanted))), Some(h), Some(me)) = (due, handles(), me()) else {
        return;
    };
    let options = Two {
        version: 1,
        first: me,
        second: lobby.as_ptr(),
    };
    let mut change = null_mut();
    let result =
        unsafe { (h.api.change_lobby)(h.lobby as Ptr, &raw const options, &raw mut change) };
    if result != SUCCESS || change.is_null() {
        return updated(result);
    }
    let set = |key: &CStr, value: &CStr, add: unsafe extern "system" fn(_, _) -> Code| {
        let data = AttributeData {
            version: 1,
            key: key.as_ptr(),
            value: Value {
                text: value.as_ptr(),
            },
            kind: TEXT_ATTRIBUTE,
        };
        let options = Two {
            version: 1,
            first: &raw const data,
            second: 0,
        };
        unsafe { add(change, &raw const options) };
    };
    for (key, value) in &wanted {
        set(key, value, h.api.add_attribute);
    }
    let key = CString::new(KEY_NAME).unwrap_or_default();
    set(&key, &my_name(), h.api.add_member_attribute);
    let options = One {
        version: 1,
        value: change,
    };
    unsafe {
        (h.api.update_lobby)(h.lobby as Ptr, &raw const options, null_mut(), update_done);
        (h.api.free_change)(change);
    }
}

unsafe extern "system" fn update_done(answer: *const Answer) {
    updated(unsafe { (*answer).result });
}

fn updated(code: Code) {
    with(|state| {
        state.updating = false;
        state.update_after = None;
        if code != SUCCESS && state.lobby.is_some() {
            state.changed = true;
            state.update_after = Some(Instant::now() + UPDATE_RETRY);
        }
    });
}

fn peer(other: SteamId, run: impl FnOnce(&Handles, &Peer) -> Code) -> bool {
    let (Some(h), Some(me), Some(other)) = (handles(), me(), user(other)) else {
        return false;
    };
    let socket = socket();
    let options = Peer {
        version: 1,
        me,
        other,
        socket: &raw const socket,
    };
    run(h, &options) == SUCCESS
}

unsafe extern "system" fn asked(request: *const Request) {
    let Some(id) = remember(unsafe { (*request).other }) else {
        return;
    };
    // Only the people in the room may send each other packets.
    if room::is_member(id) {
        accept(id);
    }
}

fn accept(id: SteamId) -> bool {
    peer(id, |h, options| unsafe {
        (h.api.accept)(h.p2p as Ptr, options)
    })
}

fn close(id: SteamId) -> bool {
    with(|state| {
        state.joiners.retain(|(from, _), _| *from != id);
        for queue in state.inbox.values_mut() {
            queue.retain(|(from, _)| *from != id);
        }
    });
    peer(id, |h, options| unsafe {
        (h.api.close)(h.p2p as Ptr, options)
    })
}

// The library may only be used from the thread that started it.
fn on_our_thread() -> bool {
    handles().is_some_and(|h| h.thread == std::thread::current().id())
}

fn send(to: SteamId, channel: u8, kind: i32, data: &[u8]) -> bool {
    if !on_our_thread() {
        with(|state| state.outbox.push((to, channel, kind, data.to_vec())));
        return true;
    }
    let (Some(h), Some(me), Some(other)) = (handles(), me(), user(to)) else {
        return false;
    };
    let number = with(|state| {
        state.sent = state.sent.wrapping_add(1);
        state.sent
    });
    let Some(parts) = parts::split(data, number.unwrap_or(0)) else {
        return false;
    };
    let socket = socket();
    parts.iter().all(|part| {
        let options = Send {
            version: 2,
            me,
            other,
            socket: &raw const socket,
            channel,
            size: part.len() as u32,
            data: part.as_ptr(),
            // Packets wait while the connection is being made.
            allow_delay: 1,
            reliability: if kind >= 2 {
                RELIABLE_ORDERED
            } else {
                UNRELIABLE
            },
            no_auto_accept: 0,
        };
        (unsafe { (h.api.send)(h.p2p as Ptr, &raw const options) }) == SUCCESS
    })
}

// Lets the library work, then collects the packets that have come in.
fn pump() {
    if !on_our_thread() {
        return;
    }
    let Some(h) = handles() else { return };
    unsafe { (h.api.tick)(h.platform as Ptr) };
    for (to, channel, kind, data) in
        with(|state| std::mem::take(&mut state.outbox)).unwrap_or_default()
    {
        send(to, channel, kind, &data);
    }
    let Some(me) = me() else { return };
    let options = Receive {
        version: 2,
        me,
        room: MAX_PACKET as u32,
        channel: null(),
    };
    for _ in 0..BACKLOG {
        let mut data = [0u8; MAX_PACKET];
        let (mut from, mut from_socket, mut channel, mut size) = (null_mut(), socket(), 0, 0);
        let result = unsafe {
            (h.api.receive)(
                h.p2p as Ptr,
                &raw const options,
                &raw mut from,
                &raw mut from_socket,
                &raw mut channel,
                data.as_mut_ptr(),
                &raw mut size,
            )
        };
        if result != SUCCESS {
            break;
        }
        let Some(id) = remember(from) else { continue };
        with(|state| {
            let joiner = state.joiners.entry((id, channel)).or_default();
            if let Some(whole) = joiner.add(&data[..(size as usize).min(MAX_PACKET)]) {
                let queue = state.inbox.entry(channel).or_default();
                if queue.len() >= BACKLOG {
                    queue.pop_front();
                }
                queue.push_back((id, whole));
            }
        });
    }
}

// A few times a second, also when there is no game.
pub(crate) fn tick() {
    if handles().is_none() {
        return;
    }
    pump();
    update_lobby();
    let due = with(|state| state.again.is_some_and(|at| Instant::now() >= at));
    if due == Some(true) {
        sign_in();
    }
}

// The engine's Steam sockets talk to whatever stands in for ISteamNetworking.
pub(crate) fn networking() -> Ptr {
    static OBJECT: OnceLock<usize> = OnceLock::new();
    *OBJECT.get_or_init(|| {
        let mut methods = [unsupported as *const () as usize; 22];
        methods[..8].copy_from_slice(&[
            send_packet as *const () as usize,
            is_packet_available as *const () as usize,
            read_packet as *const () as usize,
            accept_session as *const () as usize,
            close_session as *const () as usize,
            close_channel as *const () as usize,
            session_state as *const () as usize,
            allow_relay as *const () as usize,
        ]);
        let methods = Box::leak(Box::new(methods));
        Box::leak(Box::new(methods.as_ptr() as usize)) as *const usize as usize
    }) as Ptr
}

unsafe extern "thiscall" fn unsupported(_: Ptr) -> u32 {
    0
}

unsafe extern "thiscall" fn send_packet(
    _: Ptr,
    to: SteamId,
    data: *const u8,
    size: u32,
    kind: i32,
    channel: i32,
) -> bool {
    let data = unsafe { std::slice::from_raw_parts(data, size as usize) };
    send(to, channel as u8, kind, data)
}

unsafe extern "thiscall" fn is_packet_available(_: Ptr, size: *mut u32, channel: i32) -> bool {
    pump();
    let next = with(|state| {
        let queue = state.inbox.get(&(channel as u8))?;
        queue.front().map(|(_, data)| data.len() as u32)
    });
    let Some(Some(length)) = next else {
        return false;
    };
    unsafe { *size = length };
    true
}

unsafe extern "thiscall" fn read_packet(
    _: Ptr,
    to: *mut u8,
    room: u32,
    size: *mut u32,
    from: *mut SteamId,
    channel: i32,
) -> bool {
    pump();
    let next = with(|state| state.inbox.get_mut(&(channel as u8))?.pop_front());
    let Some(Some((sender, data))) = next else {
        return false;
    };
    let length = data.len().min(room as usize);
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), to, length);
        *size = length as u32;
        from.write_unaligned(sender);
    }
    true
}

unsafe extern "thiscall" fn accept_session(_: Ptr, who: SteamId) -> bool {
    accept(who)
}

unsafe extern "thiscall" fn close_session(_: Ptr, who: SteamId) -> bool {
    close(who)
}

unsafe extern "thiscall" fn close_channel(_: Ptr, _: SteamId, _: i32) -> bool {
    true
}

// P2PSessionState_t, of which the engine only wants to know if there is one.
unsafe extern "thiscall" fn session_state(_: Ptr, who: SteamId, state: *mut u8) -> bool {
    let known = user(who).is_some();
    unsafe {
        std::ptr::write_bytes(state, 0, 20);
        *state = u8::from(known);
    }
    known
}

unsafe extern "thiscall" fn allow_relay(_: Ptr, _: bool) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_need_every_value() {
        let text = "\u{feff}# from the portal\r\nProductId = a\r\nsandboxid=b\n DeploymentId= c \nClientId=d\nClientSecret=e=f\n";
        let settings = read_settings(text).unwrap();
        assert_eq!(settings.sandbox.to_bytes(), b"b");
        assert_eq!(settings.deployment.to_bytes(), b"c");
        assert_eq!(settings.secret.to_bytes(), b"e=f");
        let missing = read_settings(&text.replace("ClientId=d", "#ClientId=d\nClientId="));
        assert_eq!(missing, Err("ClientId is not filled in".into()));
    }

    #[test]
    fn players_get_steam_numbers_of_their_own() {
        let (a, b) = (number(b"0002aa"), number(b"0002ab"));
        assert_ne!(a, b);
        assert_eq!(a, number(b"0002aa"));
        // A person's account, in the public universe.
        assert_eq!(a >> 32, 0x0110_0001);
    }
}
