//! A level begins for all players at once. The faster computer would otherwise
//! play the start of every map alone. Until the guests are in, the server stands
//! still, and a line under the picture tells the host why.

use super::player::{self, HOST, PLAYERS};
use super::{Edit, cameras, client_base, engine_base, held};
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

// One guest, by their slot.
#[derive(Clone, Copy)]
struct Guest {
    // Was in the last map, up to its end.
    left: Option<Instant>,
    stayed: bool,
    // Has a connection, has loaded the map, and sees it.
    here: bool,
    loaded: Option<Instant>,
    is_in: bool,
}

impl Guest {
    const NEW: Guest = Guest {
        left: None,
        stayed: false,
        here: false,
        loaded: None,
        is_in: false,
    };
}

struct Wait {
    guests: [Guest; PLAYERS - HOST],
    // So many are waited for in this map.
    expected: usize,
    since: Option<Instant>,
    host_in: bool,
    // While some have no connection at all.
    absent: Option<Instant>,
    shown: bool,
    started: Option<Instant>,
}

static WAIT: Mutex<Wait> = Mutex::new(Wait::NEW);

#[derive(Debug, PartialEq)]
enum Now {
    Play,
    Hold,
    Nudge,
    Start(&'static str),
}

impl Wait {
    const NEW: Wait = Wait {
        guests: [Guest::NEW; PLAYERS - HOST],
        expected: 0,
        since: None,
        host_in: false,
        absent: None,
        shown: false,
        started: None,
    };

    fn begin(&mut self, newcomers: usize, now: Instant) {
        let was_there = |guest: &&Guest| {
            let just_left = guest
                .left
                .is_some_and(|at| now.duration_since(at) < JUST_LEFT);
            guest.stayed || just_left
        };
        let before = self.guests.iter().filter(was_there).count();
        *self = Wait {
            expected: before.max(newcomers).min(PLAYERS - HOST),
            ..Wait::NEW
        };
    }

    // `coming` says how many are in the room, if there is one.
    fn step(&mut self, coming: Option<usize>, now: Instant) -> Now {
        if self.expected == 0 {
            return Now::Play;
        }
        // A host who is still loading gets stuck if the server stands still.
        if !self.host_in {
            return Now::Play;
        }
        let since = *self.since.get_or_insert(now);
        let count = |is: fn(&Guest) -> bool| self.guests.iter().filter(|&guest| is(guest)).count();
        let (here, are_in) = (count(|guest| guest.here), count(|guest| guest.is_in));
        let mut wanted = self.expected.min(coming.unwrap_or(self.expected));
        if here >= wanted {
            self.absent = None;
        } else if now.duration_since(*self.absent.get_or_insert(now)) >= ABSENT {
            // Those who are on their way are still waited for.
            wanted = here;
        }
        self.expected = wanted;
        let why = if wanted == 0 {
            "nobody else is coming"
        } else if are_in >= wanted {
            "everyone is in"
        } else if now.duration_since(since) >= LIMIT {
            "someone takes too long"
        } else {
            let nudge = self
                .guests
                .iter()
                .filter(|guest| !guest.is_in)
                .filter_map(|guest| Some(now.duration_since(guest.loaded?)))
                .any(|t| t.as_millis() % NUDGE_EVERY.as_millis() < NUDGE.as_millis());
            return if nudge { Now::Nudge } else { Now::Hold };
        };
        self.expected = 0;
        self.started = Some(now);
        Now::Start(why)
    }
}

fn with<T>(run: impl FnOnce(&mut Wait) -> T) -> Option<T> {
    WAIT.lock().ok().map(|mut wait| run(&mut wait))
}

// For the guest on this edict, if it is one's.
fn with_guest(edict: Ptr, run: impl FnOnce(&mut Guest)) {
    let slot = unsafe { player::slot_of(edict) };
    if let Some(who) = slot.checked_sub(HOST + 1) {
        with(|wait| run(&mut wait.guests[who]));
    }
}

pub(crate) fn left(edict: Ptr) {
    with_guest(edict, |guest| {
        *guest = Guest {
            left: Some(Instant::now()),
            ..Guest::NEW
        };
    });
}

pub(crate) fn knocks(edict: Ptr) {
    with_guest(edict, |guest| guest.here = true);
}

pub(crate) fn level_over() {
    for (slot, _) in unsafe { player::others(HOST) } {
        with(|wait| wait.guests[slot - HOST - 1].stayed = true);
    }
}

pub(crate) fn begin(coop: bool) {
    let newcomers = if coop { room::guests_coming() } else { 0 };
    WAITING.store(false, Ordering::Release);
    with(|wait| {
        wait.begin(newcomers, Instant::now());
        if !coop {
            wait.expected = 0;
        }
    });
}

// The guest has loaded the map, but does not see it yet.
pub(crate) fn loaded(edict: Ptr) {
    with_guest(edict, |guest| guest.loaded = Some(Instant::now()));
}

// Someone sees the map now.
pub(crate) fn is_in(edict: Ptr) {
    if unsafe { player::slot_of(edict) } == HOST {
        with(|wait| wait.host_in = true);
    }
    with_guest(edict, |guest| {
        guest.here = true;
        guest.is_in = true;
    });
    let slot = unsafe { player::slot_of(edict) };
    if slot > HOST && session::coop_active() {
        unsafe { cameras::show_again(slot) };
    }
}

// Runs whether the server stands still or not.
pub(crate) fn frame() {
    if !session::coop_active() {
        return;
    }
    if unsafe { player::connected(HOST) }.is_none() {
        return;
    }
    let coming = room::hosting().then(room::partners);
    let step = with(|wait| {
        let time = Instant::now();
        let now = wait.step(coming, time);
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
                log("level: waiting for the other players");
                unsafe { subtitle(Some("Waiting for the other players...")) };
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
    for (_, player) in unsafe { player::everyone() } {
        if unsafe { player::alive(player) && held::item(base, player) == c"infra_phone" } {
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
        Wait::NEW
    }

    #[test]
    fn a_level_waits_for_guests_who_were_there() {
        let (mut w, now) = (wait(), Instant::now());
        w.guests[0].stayed = true;
        w.guests[2].left = Some(now);
        w.begin(0, now);
        assert_eq!(w.expected, 2);
        assert_eq!(w.step(None, now), Now::Play);
        w.host_in = true;
        assert_eq!(w.step(None, now), Now::Hold);
        for who in [0, 2] {
            assert_eq!(w.step(None, now + NUDGE), Now::Hold);
            w.guests[who].here = true;
            w.guests[who].loaded = Some(now);
            assert_eq!(w.step(None, now), Now::Nudge);
            assert_eq!(w.step(None, now + NUDGE), Now::Hold);
            assert_eq!(w.step(None, now + NUDGE_EVERY), Now::Nudge);
            w.guests[who].is_in = true;
        }
        assert!(matches!(w.step(None, now), Now::Start(_)));
        assert_eq!(w.step(None, now), Now::Play);
    }

    #[test]
    fn it_never_waits_for_nobody() {
        let (mut w, now) = (wait(), Instant::now());
        w.begin(0, now);
        assert_eq!(w.step(None, now), Now::Play);
        w.guests[0].left = Some(now);
        w.begin(0, now + JUST_LEFT);
        assert_eq!(w.step(None, now), Now::Play);
        for (coming, later) in [(Some(0), now), (Some(1), now + LIMIT)] {
            w.begin(1, now);
            w.host_in = true;
            w.guests[0].here = true;
            assert_eq!(w.step(Some(1), now), Now::Hold);
            assert!(matches!(w.step(coming, later), Now::Start(_)));
        }
    }

    #[test]
    fn those_who_do_not_come_are_given_up() {
        let (mut w, now) = (wait(), Instant::now());
        w.begin(3, now);
        w.host_in = true;
        w.guests[1].here = true;
        assert_eq!(w.step(Some(3), now), Now::Hold);
        // The one who is loading is still waited for.
        assert_eq!(w.step(Some(3), now + ABSENT), Now::Hold);
        w.guests[1].is_in = true;
        assert!(matches!(w.step(Some(3), now + ABSENT), Now::Start(_)));
    }
}
