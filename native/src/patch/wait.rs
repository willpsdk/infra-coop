//! A level begins for both players at once. The faster computer would otherwise
//! play the start of every map alone. Until the guest is in, the server stands
//! still, and a line under the picture tells the host why.

use super::player::{self, GUEST, HOST};
use super::{Edit, client_base, engine_base, held};
use crate::{Ptr, Text, command::method, console::log, room, session};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// engine.dll 6905: the game server, its state, and CBaseServer::SetPaused.
const SERVER: usize = 0x0063_FB58;
const STATE: usize = 4;
const ACTIVE: i32 = 2;
const PAUSED: i32 = 3;
const SET_PAUSED: usize = 0x0013_47C0;
// client.dll 6905: CHLClient, its CHudCloseCaption, and how that shows a line.
const CLIENT: usize = 0x005E_57D0;
const CAPTIONS: usize = 0x58;
const PROCESS_CAPTION: usize = 0x000F_1680;
const RESET: usize = 0x24 / 4;
// Its lines, and how long each still has to live.
const LINES: usize = 0x1D4;
const LINE_COUNT: usize = 0x1E0;
const TIME_LEFT: usize = 0x4FB4;

// CViewEffects::GetFadeParams and its place in the vtable.
const FADE: usize = 0x0018_0AC0;
const FADE_SLOT: usize = 0x004C_D27C;

static FADE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static WAITING: AtomicBool = AtomicBool::new(false);

type Fade = unsafe extern "thiscall" fn(Ptr, *mut u8, *mut u8, *mut u8, *mut u8, Ptr, Ptr);

pub(super) const EDITS: &[Edit] = &[Edit::hook(
    FADE_SLOT,
    FADE,
    || fade as *const () as usize,
    &FADE_ORIGINAL,
)];

// Nobody loads a map for this long. The host can go on alone.
const LIMIT: Duration = Duration::from_secs(120);
// A guest who means to come back knocks sooner than this.
const ABSENT: Duration = Duration::from_secs(25);
// The engine takes the guest out just before a map that starts afresh.
const JUST_LEFT: Duration = Duration::from_secs(5);
// A client who has loaded the map stays at the loading screen until the game
// moves on a little. So it does, for so long and so often.
const NUDGE: Duration = Duration::from_millis(60);
const NUDGE_EVERY: Duration = Duration::from_millis(1000);

// The menu takes the phone out while a level loads. Its order to put that away
// again may come before the phone is out, while the server stands still.
const PHONE_GOES: Duration = Duration::from_millis(2500);
// CBasePlayer::SelectItem
const SELECT_ITEM: usize = 0x6B8 / 4;

// The client clears its screen when it comes in, and a short wait needs no word.
const SETTLED: Duration = Duration::from_millis(700);

struct Wait {
    // Was in the last map, up to its end.
    guest_left: Option<Instant>,
    guest_stayed: bool,
    // There is someone to wait for in this one.
    expected: bool,
    since: Option<Instant>,
    host_in: bool,
    // While the guest has no connection at all.
    absent: Option<Instant>,
    guest_here: bool,
    guest_loaded: Option<Instant>,
    guest_in: bool,
    shown: bool,
    started: Option<Instant>,
}

static WAIT: Mutex<Wait> = Mutex::new(Wait {
    guest_left: None,
    guest_stayed: false,
    expected: false,
    since: None,
    host_in: false,
    absent: None,
    guest_here: false,
    guest_loaded: None,
    guest_in: false,
    shown: false,
    started: None,
});

#[derive(Debug, PartialEq)]
enum Now {
    Play,
    Hold,
    Nudge,
    Start(&'static str),
}

impl Wait {
    fn begin(&mut self, newcomer: bool, now: Instant) {
        let left = self.guest_left.take();
        let just_left = left.is_some_and(|at| now.duration_since(at) < JUST_LEFT);
        self.expected = std::mem::take(&mut self.guest_stayed) || just_left || newcomer;
        self.since = None;
        self.host_in = false;
        self.absent = None;
        self.guest_here = false;
        self.guest_loaded = None;
        self.guest_in = false;
        self.shown = false;
        self.started = None;
    }

    fn step(&mut self, partner_gone: bool, now: Instant) -> Now {
        if !self.expected {
            return Now::Play;
        }
        // A host who is still loading gets stuck if the server stands still.
        if !self.host_in {
            return Now::Play;
        }
        let since = *self.since.get_or_insert(now);
        let absent = if self.guest_here {
            self.absent = None;
            Duration::ZERO
        } else {
            now.duration_since(*self.absent.get_or_insert(now))
        };
        let why = if self.guest_in {
            "both players are in"
        } else if partner_gone {
            "your partner has left"
        } else if absent >= ABSENT {
            "your partner is not coming"
        } else if now.duration_since(since) >= LIMIT {
            "your partner takes too long"
        } else {
            let loaded = self.guest_loaded.map(|at| now.duration_since(at));
            let nudge =
                loaded.is_some_and(|t| t.as_millis() % NUDGE_EVERY.as_millis() < NUDGE.as_millis());
            return if nudge { Now::Nudge } else { Now::Hold };
        };
        self.expected = false;
        self.started = Some(now);
        Now::Start(why)
    }
}

fn with<T>(run: impl FnOnce(&mut Wait) -> T) -> Option<T> {
    WAIT.lock().ok().map(|mut wait| run(&mut wait))
}

pub(crate) fn left(edict: Ptr) {
    if unsafe { player::slot_of(edict) } == GUEST {
        with(|wait| {
            wait.guest_left = Some(Instant::now());
            wait.guest_here = false;
            wait.guest_loaded = None;
        });
    }
}

pub(crate) fn knocks(edict: Ptr) {
    if unsafe { player::slot_of(edict) } == GUEST {
        with(|wait| wait.guest_here = true);
    }
}

pub(crate) fn level_over() {
    if unsafe { player::connected(GUEST) }.is_some() {
        with(|wait| wait.guest_stayed = true);
    }
}

pub(crate) fn begin(two: bool) {
    let newcomer = two && room::guest_is_coming();
    WAITING.store(false, Ordering::Release);
    with(|wait| {
        wait.begin(newcomer, Instant::now());
        wait.expected &= two;
    });
}

// The guest has loaded the map, but does not see it yet.
pub(crate) fn loaded(edict: Ptr) {
    if unsafe { player::slot_of(edict) } == GUEST {
        with(|wait| wait.guest_loaded = Some(Instant::now()));
    }
}

// Someone sees the map now.
pub(crate) fn is_in(edict: Ptr) {
    let slot = unsafe { player::slot_of(edict) };
    with(|wait| match slot {
        HOST => wait.host_in = true,
        GUEST => wait.guest_in = true,
        _ => {}
    });
}

// Runs whether the server stands still or not.
pub(crate) fn frame() {
    if !session::coop_active() {
        return;
    }
    if unsafe { player::connected(HOST) }.is_none() {
        return;
    }
    let gone = room::hosting() && !room::has_partner();
    let step = with(|wait| {
        let time = Instant::now();
        let now = wait.step(gone, time);
        let settled = wait
            .since
            .is_some_and(|at| time.duration_since(at) >= SETTLED);
        let show = now == Now::Hold && settled && !wait.shown;
        wait.shown |= show;
        let phone_goes = wait
            .started
            .is_some_and(|at| time.duration_since(at) < PHONE_GOES);
        (now, show, wait.shown, phone_goes)
    });
    if let Some((Now::Play, .., true)) = step {
        unsafe { put_phones_away() };
    }
    match step {
        Some((Now::Hold, show, ..)) => {
            unsafe { pause(true) };
            WAITING.store(true, Ordering::Release);
            if show {
                log("level: waiting for the other player");
                unsafe { subtitle(Some("Waiting for your partner...")) };
            }
        }
        Some((Now::Nudge, ..)) => unsafe { pause(false) },
        Some((Now::Start(why), _, shown, _)) => {
            unsafe { pause(false) };
            log(&format!("level: started, {why}"));
            WAITING.store(false, Ordering::Release);
            if shown {
                unsafe { subtitle(None) };
            }
        }
        _ => {}
    }
}

unsafe fn put_phones_away() {
    type Select = unsafe extern "thiscall" fn(Ptr, Text, i32);
    let Some(base) = player::server() else { return };
    for slot in [HOST, GUEST] {
        if let Some(player) = unsafe { player::connected(slot) }
            && unsafe { player::alive(player) && held::item(base, player) == c"infra_phone" }
        {
            let select: Select = unsafe { std::mem::transmute(method(player, SELECT_ITEM)) };
            unsafe { select(player, c"infra_hands".as_ptr(), 0) };
        }
    }
}

unsafe fn pause(still: bool) {
    type SetPaused = unsafe extern "thiscall" fn(Ptr, bool);
    let Some(base) = engine_base() else { return };
    let server = (base + SERVER) as Ptr;
    let state = unsafe { server.byte_add(STATE).cast::<i32>() };
    let from = if still { ACTIVE } else { PAUSED };
    if unsafe { *state } != from {
        return;
    }
    let set: SetPaused = unsafe { std::mem::transmute(base + SET_PAUSED) };
    unsafe {
        // It refuses to pause a game for two, but not one that already is.
        *state = PAUSED;
        set(server, still);
    }
}

// Levels fade in from black, which hides the subtitles as well. The fade stands
// still with the game and goes on from there.
unsafe extern "thiscall" fn fade(
    this: Ptr,
    red: *mut u8,
    green: *mut u8,
    blue: *mut u8,
    alpha: *mut u8,
    blend: Ptr,
    more: Ptr,
) {
    let original: Fade = unsafe { std::mem::transmute(FADE_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(this, red, green, blue, alpha, blend, more) };
    if WAITING.load(Ordering::Acquire) {
        unsafe { *alpha = 0 };
    }
}

// Shows a line in the place and look of the game's subtitles, also to someone who
// has turned those off. The host's own client runs in this process.
unsafe fn subtitle(line: Option<&str>) {
    type Process = unsafe extern "thiscall" fn(Ptr, *const u16, u32, f32, Text, bool);
    type Reset = unsafe extern "thiscall" fn(Ptr);
    let Some(base) = client_base() else {
        return;
    };
    let captions = unsafe { *((base + CLIENT + CAPTIONS) as *const Ptr) };
    if captions.is_null() {
        return;
    }
    if let Some(line) = line {
        let wide: Vec<u16> = line.encode_utf16().chain([0]).collect();
        let process: Process = unsafe { std::mem::transmute(base + PROCESS_CAPTION) };
        let seconds = LIMIT.as_secs_f32();
        unsafe {
            process(captions, wide.as_ptr(), 0, seconds, c"".as_ptr(), true);
            // It fades in with the game's clock, which is not running.
            let count = *captions.byte_add(LINE_COUNT).cast::<usize>();
            let lines = *captions.byte_add(LINES).cast::<*const Ptr>();
            if count > 0 && !lines.is_null() {
                *(*lines.add(count - 1)).byte_add(TIME_LEFT).cast::<f32>() -= 2.0;
            }
        }
    } else {
        let reset: Reset = unsafe { std::mem::transmute(method(captions, RESET)) };
        unsafe { reset(captions) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait() -> Wait {
        Wait {
            guest_left: None,
            guest_stayed: false,
            expected: false,
            since: None,
            host_in: false,
            absent: None,
            guest_here: false,
            guest_loaded: None,
            guest_in: false,
            shown: false,
            started: None,
        }
    }

    #[test]
    fn a_level_waits_for_a_guest_who_was_there() {
        let (mut w, now) = (wait(), Instant::now());
        w.guest_stayed = true;
        w.begin(false, now);
        assert_eq!(w.step(false, now), Now::Play);
        w.host_in = true;
        assert_eq!(w.step(false, now), Now::Hold);
        w.guest_loaded = Some(now);
        assert_eq!(w.step(false, now), Now::Nudge);
        assert_eq!(w.step(false, now + NUDGE), Now::Hold);
        assert_eq!(w.step(false, now + NUDGE_EVERY), Now::Nudge);
        w.guest_in = true;
        assert!(matches!(w.step(false, now), Now::Start(_)));
        assert_eq!(w.step(false, now), Now::Play);
    }

    #[test]
    fn it_never_waits_for_nobody() {
        let (mut w, now) = (wait(), Instant::now());
        w.begin(false, now);
        assert_eq!(w.step(false, now), Now::Play);
        w.guest_left = Some(now);
        w.begin(false, now + JUST_LEFT);
        assert_eq!(w.step(false, now), Now::Play);
        for (gone, later) in [(true, now), (false, now + LIMIT)] {
            w.begin(true, now);
            w.host_in = true;
            w.guest_here = true;
            assert_eq!(w.step(false, now), Now::Hold);
            assert!(matches!(w.step(gone, later), Now::Start(_)));
        }
        w.begin(true, now);
        w.host_in = true;
        assert_eq!(w.step(false, now), Now::Hold);
        assert!(matches!(w.step(false, now + ABSENT), Now::Start(_)));
    }
}
