//! The co-op pages of the main menu. They are ordinary screens of the game,
//! `scripts/screens/infra_mp_*.res`, shown on the office computer. The host then
//! picks a save or a chapter on the game's own wall projector.

use super::player::PLAYERS;
use super::{Edit, client_base, outfit, player, saves};
use crate::room::{self, CODE_LENGTH, Lobby, View};
use crate::{Ptr, Text, command, command::method, console::log};
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

// client.dll 6905. The main menu's computer screen, as a vgui::PHandle.
const SCREEN: usize = 0x005F_6980;
const HANDLE_GET: usize = 0x003B_0730;
const FIND_CHILD: usize = 0x003B_2DB0;
const GLOBALS: usize = 0x005E_5704;
const SET_ENABLED: usize = 0x6C / 4;
const LOAD_SETTINGS: usize = 0x2DC / 4;
const SET_TEXT: usize = 0x2FC / 4;
const IS_ENABLED: usize = 0x70 / 4;
const PARENT: usize = 0x2C / 4;
const NAVIGATE_TO_CHILD: usize = 0x268 / 4;
const BUTTON_STATE: usize = 0x1B8;
const ARMED: u16 = 1;
// CINFRAMenuScreen: when its fade ends, and the command that follows it.
const FADE_END: usize = 0x224;
const COMMAND_READY: usize = 0x229;
const COMMAND: usize = 0x22A;
const COMMAND_SIZE: usize = 0xFF;

const STOCK_MAIN: &str = "scripts/screens/infra_menu_main.res";
const STOCK_CHAPTERS: &str = "scripts/screens/infra_menu_chapters.res";
const PLAY: &str = "scripts/screens/infra_mp_play.res";
const COOP: &str = "scripts/screens/infra_mp_coop.res";
const JOIN: &str = "scripts/screens/infra_mp_join.res";
const OUTFIT: &str = "scripts/screens/infra_mp_outfit.res";
const HOST: &str = "scripts/screens/infra_mp_lobby_host.res";
const GUEST: &str = "scripts/screens/infra_mp_lobby_guest.res";
const LOAD: &str = "scripts/screens/infra_mp_load_game.res";
const STORY_LOAD: &str = "scripts/screens/infra_mp_story_load_game.res";
const CHAPTERS: &str = "scripts/screens/infra_mp_chapters.res";

// ButtonCode_t
const KEY_0: i32 = 1;
const KEY_V: i32 = 32;
const KEY_Z: i32 = 36;
const KEY_PAD_DECIMAL: i32 = 52;
const KEY_BACKSPACE: i32 = 66;
const KEY_LEFT: i32 = 89;
const KEY_RIGHT: i32 = 91;

pub(super) type OnCommand = unsafe extern "thiscall" fn(Ptr, Text);
pub(super) type LoadSettings = unsafe extern "thiscall" fn(Ptr, Text, Text, Ptr, Ptr);
pub(super) type Think = unsafe extern "thiscall" fn(Ptr);
type KeyCode = unsafe extern "thiscall" fn(Ptr, i32);
type KeyTyped = unsafe extern "thiscall" fn(Ptr, u32);
type SetFlag = unsafe extern "thiscall" fn(Ptr, bool);
type SetText = unsafe extern "thiscall" fn(Ptr, Text, Text);

static MAIN_COMMAND: AtomicUsize = AtomicUsize::new(0);
static MAIN_LOAD: AtomicUsize = AtomicUsize::new(0);
static LOAD_COMMAND: AtomicUsize = AtomicUsize::new(0);
static LOAD_THINK: AtomicUsize = AtomicUsize::new(0);
static CHAPTERS_COMMAND: AtomicUsize = AtomicUsize::new(0);
static CHAPTERS_THINK: AtomicUsize = AtomicUsize::new(0);
static KEY_CODE: AtomicUsize = AtomicUsize::new(0);
static KEY_TYPED: AtomicUsize = AtomicUsize::new(0);
static BUTTON_ENTER: AtomicUsize = AtomicUsize::new(0);

pub(super) const EDITS: &[Edit] = &[
    // CINFRAMenuMainScreen
    Edit::hook(
        0x004F_0E54,
        0x001D_CB60,
        || main_command as *const () as usize,
        &MAIN_COMMAND,
    ),
    Edit::hook(
        0x004F_1020,
        0x003C_25F0,
        || main_load as *const () as usize,
        &MAIN_LOAD,
    ),
    // CINFRAMenuLoadGameScreen
    Edit::hook(
        0x004F_09C4,
        0x001D_B7A0,
        || load_command as *const () as usize,
        &LOAD_COMMAND,
    ),
    Edit::hook(
        0x004F_09D8,
        0x001D_B5C0,
        || load_think as *const () as usize,
        &LOAD_THINK,
    ),
    // CINFRAMenuChaptersScreen
    Edit::hook(
        0x004F_05BC,
        0x001D_B7A0,
        || chapters_command as *const () as usize,
        &CHAPTERS_COMMAND,
    ),
    Edit::hook(
        0x004F_05D0,
        0x001D_BC40,
        || chapters_think as *const () as usize,
        &CHAPTERS_THINK,
    ),
    // BaseModUI::CBaseModPanel, which has the keyboard while in the menu
    Edit::hook(
        0x004E_63F4,
        0x001B_D2D0,
        || key_code as *const () as usize,
        &KEY_CODE,
    ),
    Edit::hook(
        0x004E_63F8,
        0x003A_F3D0,
        || key_typed as *const () as usize,
        &KEY_TYPED,
    ),
    Edit::hook(
        0x004E_B3E0,
        0x001C_DF40,
        || button_enter as *const () as usize,
        &BUTTON_ENTER,
    ),
];

struct Menu {
    // The computer screen and the page it shows.
    screen: usize,
    page: String,
    shown: Option<Shown>,
    typed: String,
    copied: bool,
    // What the projector screens were last built for.
    load: (usize, Built),
    chapters: (usize, Built),
}

#[derive(Clone, Copy, PartialEq)]
enum Built {
    Stock,
    Single,
    // Counts the visits, since saves change between them.
    Coop(u32),
}

#[derive(Clone, PartialEq)]
struct Shown {
    view: View,
    typed: String,
    copied: bool,
    saves: bool,
}

static MENU: Mutex<Menu> = Mutex::new(Menu {
    screen: 0,
    page: String::new(),
    shown: None,
    typed: String::new(),
    copied: false,
    load: (0, Built::Stock),
    chapters: (0, Built::Stock),
});
static VISITS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn begin() {
    if let Ok(mut menu) = MENU.lock() {
        menu.load = (0, Built::Stock);
        menu.chapters = (0, Built::Stock);
    }
}

// Without our files the menu stays as it was.
pub(super) fn installed() -> bool {
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    *INSTALLED.get_or_init(|| {
        let game = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("infra")));
        let all = [
            PLAY, COOP, JOIN, OUTFIT, HOST, GUEST, LOAD, STORY_LOAD, CHAPTERS,
        ]
        .iter()
        .all(|page| game.as_ref().is_some_and(|game| game.join(page).is_file()));
        if !all {
            log("menu: the co-op pages are not installed");
        }
        all
    })
}

pub(super) unsafe fn text(text: Text) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

fn screen() -> Option<Ptr> {
    type Get = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    let base = client_base()?;
    let get: Get = unsafe { std::mem::transmute(base + HANDLE_GET) };
    let screen = unsafe { get((base + SCREEN) as Ptr) };
    (!screen.is_null()).then_some(screen)
}

pub(super) unsafe fn set_text(screen: Ptr, name: &CStr, value: &str) {
    let Ok(value) = CString::new(value.replace('#', " ")) else {
        return;
    };
    unsafe {
        let set: SetText = std::mem::transmute(method(screen, SET_TEXT));
        set(screen, name.as_ptr(), value.as_ptr());
    }
}

pub(super) unsafe fn child(screen: Ptr, name: &CStr) -> Option<Ptr> {
    type Find = unsafe extern "thiscall" fn(Ptr, Text, bool) -> Ptr;
    unsafe {
        let find: Find = std::mem::transmute(client_base()? + FIND_CHILD);
        let child = find(screen, name.as_ptr(), true);
        (!child.is_null()).then_some(child)
    }
}

pub(super) unsafe fn enable(screen: Ptr, name: &CStr, enabled: bool) {
    unsafe {
        if let Some(child) = child(screen, name) {
            let set: SetFlag = std::mem::transmute(method(child, SET_ENABLED));
            set(child, enabled);
        }
    }
}

unsafe fn open(screen: Ptr, page: &str) {
    let Ok(page) = CString::new(page) else { return };
    let null = std::ptr::null_mut();
    unsafe {
        let load: LoadSettings = std::mem::transmute(method(screen, LOAD_SETTINGS));
        load(screen, page.as_ptr(), std::ptr::null(), null, null);
    }
}

// Where the menu's first page leads in the current situation.
fn home(view: &View) -> &'static str {
    match &view.room {
        Some(room) if room.hosting => HOST,
        Some(_) => GUEST,
        None => STOCK_MAIN,
    }
}

// The page to change to when the room opened or closed meanwhile.
fn follow(page: &str, view: &View) -> Option<&'static str> {
    let lobby = page == HOST || page == GUEST;
    match &view.room {
        _ if page == OUTFIT => None,
        Some(_) if page != home(view) => Some(home(view)),
        None if lobby => Some(COOP),
        _ => None,
    }
}

fn boxes(typed: &str) -> String {
    let mut letters: Vec<String> = typed.chars().map(String::from).collect();
    letters.resize(CODE_LENGTH, "_".into());
    letters.join("  ")
}

fn status(view: &View, idle: &'static str) -> &'static str {
    [view.problem, view.busy, idle]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or("")
}

fn lobby_status(room: &Lobby, saves: bool, copied: bool) -> String {
    let here = match room.others.as_slice() {
        [] if copied => return "Code copied. Give it to your friends.".into(),
        [] => return format!("Give this code to your friends. Up to {PLAYERS} can play."),
        _ if !room.hosting && room.playing => return "The game is running.".into(),
        _ if !room.hosting => return "Waiting for the host to choose a game...".into(),
        [name] => format!("{name} is here."),
        others => format!("{} players are here.", others.len() + 1),
    };
    let next = if room.playing {
        "The game is running."
    } else if saves {
        "Continue your story or start a new game."
    } else {
        "Start a new game."
    };
    format!("{here} {next}")
}

// What each line of the list of players says, the host first.
fn players(room: &Lobby) -> [String; PLAYERS] {
    let mut names: Vec<&str> = room.others.iter().map(String::as_str).collect();
    // A guest comes after the host, who may not be known yet.
    let mine = if room.hosting { 0 } else { 1 };
    if names.len() < mine {
        names.push("...");
    }
    names.insert(mine, &room.me);
    std::array::from_fn(|i| (*names.get(i).unwrap_or(&"Open")).into())
}

unsafe fn show(screen: Ptr, page: &str, shown: &Shown) {
    let view = &shown.view;
    unsafe {
        match page {
            COOP => {
                set_text(
                    screen,
                    c"status",
                    status(view, "Play INFRA with up to three friends."),
                );
                enable(screen, c"create_button", view.busy.is_empty());
                enable(screen, c"join_button", view.busy.is_empty());
            }
            JOIN => {
                let idle = "Type the code from the host's screen.";
                set_text(screen, c"status", status(view, idle));
                set_text(screen, c"code", &boxes(&shown.typed));
                let full = shown.typed.len() == CODE_LENGTH;
                enable(screen, c"join_button", full && view.busy.is_empty());
            }
            HOST | GUEST => {
                let Some(room) = &view.room else { return };
                set_text(screen, c"code", &boxes(&room.code));
                let lines = [c"player_1", c"player_2", c"player_3", c"player_4"];
                for (line, name) in lines.into_iter().zip(players(room)) {
                    set_text(screen, line, &name);
                }
                let count = format!("PLAYERS  {} / {PLAYERS}", room.others.len() + 1);
                set_text(screen, c"players_title", &count);
                set_text(
                    screen,
                    c"status",
                    &lobby_status(room, shown.saves, shown.copied),
                );
                let together = !room.others.is_empty();
                enable(screen, c"continue_button", together && shown.saves);
                enable(screen, c"load_button", together && shown.saves);
                enable(screen, c"new_button", together);
                enable(screen, c"rejoin_button", room.playing);
            }
            _ => {}
        }
    }
}

// Keeps the visible page up to date. Called a few times a second.
pub(crate) fn tick() {
    if !installed() {
        return;
    }
    let Some(screen) = screen() else { return };
    let view = room::view();
    let page = {
        let Ok(menu) = MENU.lock() else { return };
        if menu.screen != screen as usize {
            return;
        }
        menu.page.clone()
    };
    if let Some(next) = follow(&page, &view) {
        return unsafe { open(screen, next) };
    }
    if page == OUTFIT {
        return unsafe { outfit::page::read(screen) };
    }
    if ![COOP, JOIN, HOST, GUEST].contains(&page.as_str()) {
        return;
    }
    let saves = page == HOST && {
        saves::find();
        !saves::all().is_empty()
    };
    let shown = {
        let Ok(mut menu) = MENU.lock() else { return };
        let shown = Shown {
            view,
            typed: menu.typed.clone(),
            copied: menu.copied,
            saves,
        };
        if menu.shown.as_ref() == Some(&shown) {
            return;
        }
        menu.shown = Some(shown.clone());
        shown
    };
    unsafe { show(screen, &page, &shown) };
}

// Every page of the computer screen passes through here.
unsafe extern "thiscall" fn main_load(this: Ptr, file: Text, path: Text, keys: Ptr, when: Ptr) {
    let original: LoadSettings = unsafe { std::mem::transmute(MAIN_LOAD.load(Ordering::Acquire)) };
    let mut page = unsafe { text(file) };
    let mut keys = keys;
    if page == STOCK_MAIN && installed() {
        page = home(&room::view()).into();
        if page != STOCK_MAIN {
            // The first page of a new menu comes read already.
            keys = std::ptr::null_mut();
        }
    }
    let Ok(file) = CString::new(page.as_str()) else {
        return;
    };
    outfit::page::leave();
    if let Ok(mut menu) = MENU.lock() {
        menu.screen = this as usize;
        menu.page = page;
        menu.shown = None;
        menu.copied = false;
    }
    unsafe { original(this, file.as_ptr(), path, keys, when) };
}

unsafe extern "thiscall" fn main_command(this: Ptr, command: Text) {
    let original: OnCommand = unsafe { std::mem::transmute(MAIN_COMMAND.load(Ordering::Acquire)) };
    let trigger = |what: &CStr| unsafe { original(this, what.as_ptr()) };
    match unsafe { text(command) }.as_str() {
        "play" if installed() => unsafe { open(this, PLAY) },
        "coop_story" => trigger(c"play"),
        "coop" => {
            room::forget_problem();
            let view = room::view();
            let page = view.room.as_ref().map_or(COOP, |_| home(&view));
            unsafe { open(this, page) };
        }
        "coop_outfit" => unsafe { open(this, OUTFIT) },
        "coop_create" => room::create(),
        "coop_enter" => {
            room::forget_problem();
            if let Ok(mut menu) = MENU.lock() {
                menu.typed.clear();
            }
            unsafe { open(this, JOIN) };
        }
        "coop_join" => join(),
        "coop_paste" => paste(),
        "coop_copy" => {
            if let Some(room) = room::view().room
                && clipboard::write(&room.code)
                && let Ok(mut menu) = MENU.lock()
            {
                menu.copied = true;
            }
        }
        "coop_leave" => room::leave(),
        "coop_rejoin" => room::rejoin(),
        "coop_continue" => {
            if let Some(save) = saves::all().first() {
                unsafe { fade_into(this, &format!("load {save}")) };
            }
        }
        "coop_load" => {
            VISITS.fetch_add(1, Ordering::AcqRel);
            trigger(c"engine ent_fire menu_load_game_relay trigger");
        }
        "coop_new" => {
            VISITS.fetch_add(1, Ordering::AcqRel);
            trigger(c"engine ent_fire menu_chapters_relay trigger");
        }
        _ => unsafe { original(this, command) },
    }
    tick();
}

fn join() {
    if let Some(typed) = MENU.lock().ok().map(|menu| menu.typed.clone()) {
        room::join(&typed);
    }
}

fn paste() {
    if !room::view().busy.is_empty() {
        return;
    }
    let code = room::tidy_code(&clipboard::read().unwrap_or_default());
    if let Ok(mut menu) = MENU.lock()
        && !code.is_empty()
    {
        menu.typed = code;
    }
    join_when_complete();
}

fn join_when_complete() {
    if MENU
        .lock()
        .is_ok_and(|menu| menu.typed.len() == CODE_LENGTH)
    {
        join();
    }
}

// Starts a game the way the menu does, but for several. The stock path goes through
// the matchmaking of the engine, which only knows games for one.
unsafe fn fade_into(screen: Ptr, command: &str) {
    let Some(base) = client_base() else { return };
    if command.len() >= COMMAND_SIZE {
        return;
    }
    let seconds = [
        c"infra_transition_fade_out_time",
        c"infra_transition_fade_out_hold_time",
    ]
    .into_iter()
    .filter_map(command::number)
    .sum::<f32>();
    unsafe {
        let now = *(*((base + GLOBALS) as *const Ptr))
            .byte_add(0xC)
            .cast::<f32>();
        let to = screen.byte_add(COMMAND).cast::<u8>();
        std::ptr::copy_nonoverlapping(command.as_ptr(), to, command.len());
        to.add(command.len()).write(0);
        screen.byte_add(COMMAND_READY).cast::<u8>().write(1);
        screen
            .byte_add(FADE_END)
            .cast::<f32>()
            .write_unaligned(now + seconds);
    }
    log(&format!("menu: starting \"{command}\""));
}

// What a click on the wall projector starts while hosting a room.
fn coop_command(command: &str) -> Option<String> {
    let word = command.split_whitespace().nth(1)?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if !word.chars().all(plain) {
        return None;
    }
    match command.split_whitespace().next()? {
        "map" => Some(format!("maxplayers {PLAYERS};map {word}")),
        "load" => Some(format!("load {word}")),
        _ => None,
    }
}

unsafe fn projector_command(this: Ptr, command: Text, original: &AtomicUsize) {
    if room::hosting()
        && let Some(start) = coop_command(&unsafe { text(command) })
    {
        player::queue(c"ent_fire menu_main_relay trigger\n");
        return unsafe { fade_into(this, &start) };
    }
    let original: OnCommand = unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    unsafe { original(this, command) };
}

unsafe extern "thiscall" fn load_command(this: Ptr, command: Text) {
    unsafe { projector_command(this, command, &LOAD_COMMAND) };
}

unsafe extern "thiscall" fn chapters_command(this: Ptr, command: Text) {
    unsafe { projector_command(this, command, &CHAPTERS_COMMAND) };
}

// The projector screens list the saves once, when the menu starts. Build them
// again for co-op, and once more for single-player afterwards.
unsafe fn rebuild(this: Ptr, part: fn(&mut Menu) -> &mut (usize, Built), pages: [&str; 2]) {
    if !installed() {
        return;
    }
    let wanted = if room::hosting() {
        Built::Coop(VISITS.load(Ordering::Acquire) as u32)
    } else {
        Built::Single
    };
    {
        let Ok(mut menu) = MENU.lock() else { return };
        let built = part(&mut menu);
        if built.0 != this as usize {
            *built = (this as usize, Built::Stock);
        }
        if built.1 == wanted {
            return;
        }
        built.1 = wanted;
    }
    unsafe { open(this, pages[usize::from(wanted != Built::Single)]) };
}

unsafe extern "thiscall" fn load_think(this: Ptr) {
    unsafe { rebuild(this, |menu| &mut menu.load, [STORY_LOAD, LOAD]) };
    let original: Think = unsafe { std::mem::transmute(LOAD_THINK.load(Ordering::Acquire)) };
    unsafe { original(this) };
}

unsafe extern "thiscall" fn chapters_think(this: Ptr) {
    let pages = [STOCK_CHAPTERS, CHAPTERS];
    unsafe { rebuild(this, |menu| &mut menu.chapters, pages) };
    let original: Think = unsafe { std::mem::transmute(CHAPTERS_THINK.load(Ordering::Acquire)) };
    unsafe { original(this) };
}

// Whether keys go into the room code now.
fn typing() -> bool {
    showing(JOIN).is_some()
}

fn showing(page: &str) -> Option<Ptr> {
    let screen = screen()?;
    MENU.lock()
        .is_ok_and(|menu| menu.screen == screen as usize && menu.page == page)
        .then_some(screen)
}

pub(super) unsafe fn armed(button: Ptr) -> bool {
    unsafe { *button.byte_add(BUTTON_STATE).cast::<u16>() & ARMED != 0 }
}

unsafe extern "thiscall" fn key_code(this: Ptr, code: i32) {
    if typing() {
        match code {
            KEY_BACKSPACE => {
                if room::view().busy.is_empty()
                    && let Ok(mut menu) = MENU.lock()
                {
                    menu.typed.pop();
                }
                room::forget_problem();
                return tick();
            }
            KEY_V if clipboard::control_held() => {
                paste();
                return tick();
            }
            // They are letters here, not ways to move through the menu.
            KEY_0..=KEY_Z | 37..=KEY_PAD_DECIMAL => return,
            _ => {}
        }
    }
    if (code == KEY_LEFT || code == KEY_RIGHT)
        && let Some(screen) = showing(OUTFIT)
    {
        let by = if code == KEY_LEFT { -1 } else { 1 };
        return unsafe { outfit::page::step(screen, by) };
    }
    let original: KeyCode = unsafe { std::mem::transmute(KEY_CODE.load(Ordering::Acquire)) };
    unsafe { original(this, code) };
}

// Returns whether there was room for another letter.
fn add(letter: char) -> bool {
    MENU.lock().is_ok_and(|mut menu| {
        let fits = menu.typed.len() < CODE_LENGTH;
        if fits {
            menu.typed.push(letter);
        }
        fits
    })
}

unsafe extern "thiscall" fn key_typed(this: Ptr, typed: u32) {
    if typing() {
        let letter = char::from_u32(typed & 0xFFFF).and_then(room::letter);
        if let Some(letter) = letter
            && add(letter)
        {
            room::forget_problem();
            join_when_complete();
        }
        return tick();
    }
    let original: KeyTyped = unsafe { std::mem::transmute(KEY_TYPED.load(Ordering::Acquire)) };
    unsafe { original(this, typed) };
}

fn on_our_page() -> bool {
    MENU.lock()
        .is_ok_and(|menu| [PLAY, COOP, JOIN, OUTFIT, HOST, GUEST].contains(&menu.page.as_str()))
}

unsafe extern "thiscall" fn button_enter(this: Ptr) {
    type Test = unsafe extern "thiscall" fn(Ptr) -> bool;
    type Parent = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    type Navigate = unsafe extern "thiscall" fn(Ptr, Ptr);
    let original: Think = unsafe { std::mem::transmute(BUTTON_ENTER.load(Ordering::Acquire)) };
    unsafe {
        original(this);
        let enabled: Test = std::mem::transmute(method(this, IS_ENABLED));
        if armed(this) || !on_our_page() || !enabled(this) {
            return;
        }
        let parent: Parent = std::mem::transmute(method(this, PARENT));
        let list = parent(this);
        if !list.is_null() {
            let navigate: Navigate = std::mem::transmute(method(list, NAVIGATE_TO_CHILD));
            navigate(list, this);
        }
    }
}

mod clipboard {
    use crate::Ptr;

    const TEXT: u32 = 13; // CF_UNICODETEXT
    const MOVEABLE: u32 = 2;
    const CONTROL: i32 = 0x11;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(window: Ptr) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardData(format: u32) -> Ptr;
        fn SetClipboardData(format: u32, data: Ptr) -> Ptr;
        fn GetKeyState(key: i32) -> i16;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, size: usize) -> Ptr;
        fn GlobalFree(memory: Ptr) -> Ptr;
        fn GlobalLock(memory: Ptr) -> *mut u16;
        fn GlobalUnlock(memory: Ptr) -> i32;
        fn GlobalSize(memory: Ptr) -> usize;
    }

    pub(super) fn control_held() -> bool {
        unsafe { GetKeyState(CONTROL) < 0 }
    }

    pub(super) fn read() -> Option<String> {
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let data = GetClipboardData(TEXT);
            let mut text = None;
            if !data.is_null() {
                let from = GlobalLock(data);
                if !from.is_null() {
                    // A room code is short, whatever else has been copied.
                    let size = (GlobalSize(data) / 2).min(256);
                    let units = std::slice::from_raw_parts(from, size);
                    let end = units.iter().position(|&unit| unit == 0).unwrap_or(size);
                    text = Some(String::from_utf16_lossy(&units[..end]));
                    GlobalUnlock(data);
                }
            }
            CloseClipboard();
            text
        }
    }

    pub(super) fn write(text: &str) -> bool {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return false;
            }
            EmptyClipboard();
            let memory = GlobalAlloc(MOVEABLE, units.len() * 2);
            let to = if memory.is_null() {
                std::ptr::null_mut()
            } else {
                GlobalLock(memory)
            };
            let mut written = false;
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(units.as_ptr(), to, units.len());
                GlobalUnlock(memory);
                written = !SetClipboardData(TEXT, memory).is_null();
            }
            // The clipboard owns the memory only once it has taken it.
            if !written && !memory.is_null() {
                GlobalFree(memory);
            }
            CloseClipboard();
            written
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(hosting: Option<bool>) -> View {
        View {
            room: hosting.map(|hosting| Lobby {
                code: "ABC234".into(),
                hosting,
                me: "Me".into(),
                others: Vec::new(),
                playing: false,
            }),
            ..View::default()
        }
    }

    #[test]
    fn pages_follow_the_room() {
        assert_eq!(follow(COOP, &view(Some(true))), Some(HOST));
        assert_eq!(follow(JOIN, &view(Some(false))), Some(GUEST));
        assert_eq!(follow(HOST, &view(Some(true))), None);
        assert_eq!(follow(GUEST, &view(None)), Some(COOP));
        assert_eq!(follow(STOCK_MAIN, &view(None)), None);
        assert_eq!(follow(JOIN, &view(None)), None);
        assert_eq!(follow(OUTFIT, &view(Some(true))), None);
        assert_eq!(follow(OUTFIT, &view(None)), None);
        assert_eq!(home(&view(None)), STOCK_MAIN);
    }

    #[test]
    fn everyone_is_listed_after_the_host() {
        let mut room = view(Some(true)).room.unwrap();
        assert_eq!(players(&room), ["Me", "Open", "Open", "Open"]);
        room.others = vec!["Ann".into(), "Bob".into(), "Cat".into()];
        assert_eq!(players(&room), ["Me", "Ann", "Bob", "Cat"]);
        assert!(lobby_status(&room, true, false).starts_with("4 players are here. Continue"));
        room.hosting = false;
        assert_eq!(players(&room), ["Ann", "Me", "Bob", "Cat"]);
        room.others.clear();
        assert_eq!(players(&room), ["...", "Me", "Open", "Open"]);
    }

    #[test]
    fn projector_clicks_start_a_game_for_four() {
        let start = |command| coop_command(command);
        assert_eq!(
            start("map infra_c1_m1_office").as_deref(),
            Some("maxplayers 4;map infra_c1_m1_office")
        );
        assert_eq!(start("load slot_1").as_deref(), Some("load slot_1"));
        assert_eq!(start("engine ent_fire menu_main_relay trigger"), None);
        assert_eq!(start("map a;quit"), None);
        assert_eq!(start("load"), None);
    }

    #[test]
    fn the_code_is_easy_to_read() {
        assert_eq!(boxes("AB"), "A  B  _  _  _  _");
        assert_eq!(boxes("ABC234"), "A  B  C  2  3  4");
    }
}
