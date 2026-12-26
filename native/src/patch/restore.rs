use super::player::PLAYERS;
use super::{Edit, engine_base};
use crate::{CStr, Ptr, Text, checkpoint, console::log, session};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(super) mod join;
pub(super) mod places;
mod recipients;
pub(crate) mod retry;
mod view;

const CLIENT_COUNT: usize = 0x0063_FC78;
static RESTORED: AtomicBool = AtomicBool::new(false);

// CClientState::ConnectionClosing, engine.dll 6905.
const SLOT: usize = 0x0034_001C;
const SIGNON: usize = 0x68;
const CHALLENGE: i32 = 1;
const SPAWNED: i32 = 5;
// Address list of the last connection, engine.dll 6905. The engine's own retry
// quotes the address, which INFRA's `connect` cannot parse.
const ADDRESSES: usize = 0x30;
const ADDRESS_COUNT: usize = 0x0009_5EC0;
const ADDRESS_AT: usize = 0x0006_1430;
const STRING_GET: usize = 0x0026_4840;
// How long the goodbye of a map hosted here can take to arrive.
const GOODBYE: Duration = Duration::from_secs(5);
static CLIENT: AtomicUsize = AtomicUsize::new(0);

#[link(name = "user32")]
unsafe extern "system" {
    fn SetTimer(
        window: Ptr,
        id: usize,
        ms: u32,
        run: unsafe extern "system" fn(Ptr, u32, usize, u32),
    ) -> usize;
    fn KillTimer(window: Ptr, id: usize) -> i32;
}

// Runs on the main thread, from the game's own message loop.
unsafe extern "system" fn rejoin(_: Ptr, _: u32, id: usize, _: u32) {
    unsafe { KillTimer(std::ptr::null_mut(), id) };
    let client = CLIENT.swap(0, Ordering::AcqRel) as *const u8;
    let Some(base) = engine_base() else { return };
    // Still at the menu, not in another game the player has picked since.
    if !client.is_null()
        && unsafe { *client.add(SIGNON).cast::<i32>() } == 0
        && !session::coop_active()
        && let Some(address) = unsafe { retry::server_address(base, client as Ptr) }
    {
        log("connect: the host restarted, joining again");
        retry::connect(&address);
    }
}
type Closing = unsafe extern "thiscall" fn(Ptr, Text);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOAD: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(0);
type Load = unsafe extern "thiscall" fn(Ptr, Text, u32, u32) -> bool;
// CBaseServer: how many it could ever have, from the game's GetPlayerLimits.
const MOST: usize = 0x228;
type SetLimit = unsafe extern "thiscall" fn(Ptr, i32);

fn hook() -> usize {
    closing as *const () as usize
}

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(SLOT, 0x001C_D6E0, hook, &ORIGINAL),
    Edit::hook(
        0x0036_488C,
        0x0019_3520,
        || load_game as *const () as usize,
        &LOAD,
    ),
    Edit::hook(
        0x0035_0D84,
        0x0012_3C70,
        || set_limit as *const () as usize,
        &LIMIT,
    ),
    view::SET_VIEW,
    view::CLIENT_UPDATE,
    recipients::MESSAGE_END,
];

pub(crate) fn available() -> bool {
    engine_base().is_some_and(|base| unsafe { *((base + SLOT) as *const usize) == hook() })
}

// mp_load tears down the old listen server before activating its replacement.
// A loopback disconnect can still be queued when the new handshake starts.
enum Restore {
    Idle,
    Loading,
    Connecting(Instant),
}

static STATE: Mutex<Restore> = Mutex::new(Restore::Idle);
static SHUTDOWN: Mutex<Option<Instant>> = Mutex::new(None);

unsafe extern "thiscall" fn load_game(this: Ptr, name: Text, tools: u32, quick: u32) -> bool {
    let original: Load = unsafe { std::mem::transmute(LOAD.load(Ordering::Acquire)) };
    let coop = !name.is_null() && checkpoint::starts_loading(unsafe { CStr::from_ptr(name) });
    view::reset_report();
    recipients::reset_report();
    RESTORED.store(coop, Ordering::Release);
    if let Ok(mut state) = STATE.lock() {
        *state = if coop {
            Restore::Loading
        } else {
            Restore::Idle
        };
    }

    let ok = unsafe { original(this, name, tools, quick) };
    if !ok {
        checkpoint::failed_loading();
        clear();
    }
    ok
}

unsafe extern "thiscall" fn set_limit(server: Ptr, requested: i32) {
    let original: SetLimit = unsafe { std::mem::transmute(LIMIT.load(Ordering::Acquire)) };
    // The game itself knows co-op for two at most.
    unsafe { server.byte_add(MOST).cast::<i32>().write(PLAYERS as i32) };
    let loading = STATE
        .lock()
        .is_ok_and(|state| matches!(*state, Restore::Loading));
    // A new co-op map asks for two, a restored game only for the host.
    if requested == 2 || loading && requested == 1 {
        // Host_NewGame copies members/numSlots here before calling SetMaxClients.
        unsafe { server.byte_add(0x180).cast::<i32>().write(PLAYERS as i32) };
        log(&format!("session: opening {PLAYERS} places"));
        unsafe { original(server, PLAYERS as i32) };
    } else {
        unsafe { original(server, requested) };
    }
}

pub(crate) fn clear() {
    RESTORED.store(false, Ordering::Release);
    connected();
}

pub(crate) fn connected() {
    if let Ok(mut state) = STATE.lock() {
        *state = Restore::Idle;
    }
}

// The map this process hosted itself has just ended.
pub(crate) fn local_shutdown() {
    if let Ok(mut time) = SHUTDOWN.lock() {
        *time = Some(Instant::now());
    }
}

fn recent_shutdown(limit: Duration) -> bool {
    SHUTDOWN
        .lock()
        .is_ok_and(|time| time.is_some_and(|t| t.elapsed() < limit))
}

// The host connects to the new map next, however long that took to load.
pub(crate) fn activate(max: i32) {
    if let Ok(mut state) = STATE.lock() {
        *state = if session::is_coop(max) {
            Restore::Connecting(Instant::now())
        } else {
            Restore::Idle
        };
    }
}

fn take_pending() -> bool {
    let Ok(mut state) = STATE.lock() else {
        return false;
    };
    let Restore::Connecting(start) = *state else {
        return false;
    };
    *state = Restore::Idle;
    start.elapsed() < Duration::from_secs(2)
}

unsafe extern "thiscall" fn closing(client: Ptr, reason: Text) {
    let signon = unsafe { *client.byte_add(SIGNON).cast::<i32>() };
    if signon == CHALLENGE
        && !reason.is_null()
        && unsafe { CStr::from_ptr(reason) } == c"Server shutting down"
    {
        if take_pending() {
            log("checkpoint: ignored previous server shutdown during host reconnect");
            return;
        }
        // `connect` from the main menu shuts down the menu's own background map.
        // Its goodbye arrives after the new handshake has started and used to
        // cancel it, so the command had to be entered a second time. No server
        // can end a session that is still at the challenge stage.
        if recent_shutdown(GOODBYE) {
            log("connect: ignored the shutdown of our own menu map");
            return;
        }
    }

    retry::closed(signon);

    // The host loads a checkpoint by restarting its server. Follow it back in.
    let follow = signon >= SPAWNED
        && !reason.is_null()
        && unsafe { CStr::from_ptr(reason) } == c"Server shutting down"
        && !recent_shutdown(GOODBYE)
        && !session::coop_active();
    let original: Closing = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(client, reason) };
    if follow {
        CLIENT.store(client as usize, Ordering::Release);
        // The disconnect clears the command queue on the next frame.
        unsafe { SetTimer(std::ptr::null_mut(), 0, 1500, rejoin) };
    }
}
