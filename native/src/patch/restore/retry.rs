//! Finishes a join that was cut short. `connect` ends the game that runs behind
//! the main menu, and its shutdown can take the new connection down with it. The
//! command then had to be typed again.

use super::super::{engine_base, menu, player, radio};
use super::{ADDRESS_AT, ADDRESS_COUNT, ADDRESSES, SIGNON, SPAWNED, STRING_GET};
use super::{KillTimer, SetTimer, recent_shutdown};
use crate::{Ptr, Text, console::log, room, session};
use std::ffi::{CStr, CString};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// GetBaseLocalClient and the connection attempts it has made, engine.dll 6905.
const LOCAL_CLIENT: usize = 0x0009_6020;
const ATTEMPTS: usize = 0x28;
// So many unanswered attempts mean that nobody is there.
const UNANSWERED: i32 = 3;
const RETRIES: u32 = 3;
const PERIOD: u32 = 250;
// The server has let this player in, but has said nothing for so many looks. It
// has already forgotten them again.
const CONNECTED: i32 = 2;
const SILENT: u32 = 24;
const PAUSE: Duration = Duration::from_secs(1);
// A join lost this soon after the menu's game has ended is blamed on it. Later
// on it was the player who left.
const BLAME: Duration = Duration::from_secs(4);

static TIMER: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, PartialEq)]
struct Join {
    address: String,
    retries: u32,
    lost: Option<Instant>,
    // The server or the menu's game ended it, not the player.
    cut: bool,
    silent: u32,
    follow: Option<Instant>,
    asked: i32,
}

const FOLLOW: Duration = Duration::from_secs(120);
const ADRIFT: Duration = Duration::from_secs(8);

static JOIN: Mutex<Option<Join>> = Mutex::new(None);

// What the engine's connection looks like at one moment.
struct View<'a> {
    signon: i32,
    attempts: i32,
    address: Option<&'a str>,
}

fn is_remote(address: &str) -> bool {
    !address.starts_with("localhost") && !address.starts_with("loopback")
}

// Follows a join and returns the address when it has to be made again.
fn step(join: &mut Option<Join>, view: &View, blamed: bool, now: Instant) -> Option<String> {
    let remote = view.address.filter(|a| is_remote(a));
    if let Some(address) = remote
        && view.signon > 0
    {
        let following = join
            .as_ref()
            .and_then(|join| join.follow)
            .is_some_and(|until| now < until);
        let unanswered = !following && view.signon < CONNECTED && view.attempts >= UNANSWERED;
        if view.signon >= SPAWNED || unanswered {
            *join = None;
            return None;
        }
        match join {
            Some(join) if join.address == address => {
                join.lost = None;
                join.asked = view.attempts;
                join.silent = if view.signon == CONNECTED {
                    join.silent + 1
                } else {
                    0
                };
                if join.silent >= SILENT && join.retries < RETRIES {
                    join.silent = 0;
                    join.retries += 1;
                    return Some(address.into());
                }
            }
            _ => {
                *join = Some(Join {
                    address: address.into(),
                    retries: 0,
                    lost: None,
                    cut: false,
                    silent: 0,
                    follow: None,
                    asked: view.attempts,
                });
            }
        }
        return None;
    }
    let current = join.as_mut()?;
    let following = current.follow.is_some_and(|until| now < until);
    let lost = *current.lost.get_or_insert_with(|| {
        current.cut |= following && current.asked >= UNANSWERED;
        // The menu's game can also have taken the client over.
        current.cut |= blamed || (view.signon > 0 && remote.is_none());
        now
    });
    if now.duration_since(lost) < PAUSE {
        return None;
    }
    if current.retries >= RETRIES && !following || !current.cut {
        *join = None;
        return None;
    }
    current.retries += 1;
    current.cut = false;
    current.lost = None;
    Some(current.address.clone())
}

// The server closed the connection. Called with the state it was in.
pub(super) fn closed(signon: i32) {
    if signon > 0
        && signon < SPAWNED
        && let Ok(mut join) = JOIN.lock()
        && let Some(join) = join.as_mut()
    {
        join.cut = true;
    }
}

pub(super) fn follow(address: &str) {
    if let Ok(mut join) = JOIN.lock() {
        *join = Some(Join {
            address: address.into(),
            retries: 0,
            lost: None,
            cut: true,
            silent: 0,
            follow: Some(Instant::now() + FOLLOW),
            asked: 0,
        });
    }
    connect(address);
}

#[derive(Debug, PartialEq)]
struct Drift {
    guest: bool,
    since: Option<Instant>,
}

static DRIFT: Mutex<Drift> = Mutex::new(Drift {
    guest: false,
    since: None,
});

impl Drift {
    fn step(&mut self, view: &View, elsewhere: bool, now: Instant) -> bool {
        if view.signon > 0 || elsewhere {
            self.since = None;
            self.guest = !elsewhere
                && (self.guest || view.signon >= SPAWNED && view.address.is_some_and(is_remote));
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let adrift = self.guest && now.duration_since(since) >= ADRIFT;
        self.guest &= !adrift;
        adrift
    }
}

// The first server the client was told to connect to.
pub(super) unsafe fn server_address(base: usize, client: Ptr) -> Option<String> {
    type Count = unsafe extern "thiscall" fn(Ptr) -> i32;
    type At = unsafe extern "thiscall" fn(Ptr, i32) -> Ptr;
    type Get = unsafe extern "thiscall" fn(Ptr) -> Text;
    let (count, at, get): (Count, At, Get) = unsafe {
        (
            std::mem::transmute::<usize, Count>(base + ADDRESS_COUNT),
            std::mem::transmute::<usize, At>(base + ADDRESS_AT),
            std::mem::transmute::<usize, Get>(base + STRING_GET),
        )
    };
    let list = unsafe { client.byte_add(ADDRESSES) };
    if unsafe { count(list) } < 1 {
        return None;
    }
    let text = unsafe { get(at(list, 0).byte_add(0x10)) };
    if text.is_null() {
        return None;
    }
    let address = unsafe { CStr::from_ptr(text) }.to_str().ok()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || ".:-[]".contains(c);
    (!address.is_empty() && address.chars().all(plain)).then(|| address.into())
}

pub(crate) fn connect(address: &str) {
    if let Ok(command) = CString::new(format!("connect {address}\n")) {
        player::queue(&command);
    }
}

// Whether the last server the client was sent to is this one.
pub(crate) fn connected_to(address: &str) -> bool {
    client().is_some_and(|(base, client)| {
        unsafe { server_address(base, client) }.is_some_and(|last| last == address)
    })
}

// Whether this player is in someone else's game.
pub(crate) fn is_guest() -> bool {
    client().is_some_and(|(base, client)| {
        let signon = unsafe { *client.byte_add(SIGNON).cast::<i32>() };
        signon > 0
            && unsafe { server_address(base, client) }.is_some_and(|address| is_remote(&address))
    })
}

fn client() -> Option<(usize, Ptr)> {
    type Local = unsafe extern "C" fn() -> Ptr;
    let base = engine_base()?;
    let local: Local = unsafe { std::mem::transmute(base + LOCAL_CLIENT) };
    let client = unsafe { local() };
    // The accessor adds 8 to a pointer that is not there at first.
    ((client as usize) >= 0x1_0000).then_some((base, client))
}

// Runs on the main thread, from the game's own message loop.
unsafe extern "system" fn poll(_: Ptr, _: u32, _: usize, _: u32) {
    crate::command::spare_memory();
    room::tick();
    menu::tick();
    radio::screen::tick();
    let Some((base, client)) = client() else {
        return;
    };
    let address = unsafe { server_address(base, client) };
    let view = View {
        signon: unsafe { *client.byte_add(SIGNON).cast::<i32>() },
        attempts: unsafe { *client.byte_add(ATTEMPTS).cast::<i32>() },
        address: address.as_deref(),
    };
    let again = JOIN.lock().ok().and_then(|mut join| {
        if session::coop_active() {
            *join = None;
        }
        step(&mut join, &view, recent_shutdown(BLAME), Instant::now())
    });
    let adrift = DRIFT
        .lock()
        .is_ok_and(|mut drift| drift.step(&view, session::has_map(), Instant::now()));
    if adrift && again.is_none() {
        log("connect: the game is over, back to the menu");
        player::queue(c"disconnect;map_background main_menu\n");
    }
    if let Some(address) = again {
        log("connect: the join was cut short, trying again");
        connect(&address);
    }
}

pub(crate) fn watch() {
    let timer = unsafe { SetTimer(std::ptr::null_mut(), 0, PERIOD, poll) };
    TIMER.store(timer, Ordering::Release);
}

pub(crate) fn stop() {
    let timer = TIMER.swap(0, Ordering::AcqRel);
    if timer != 0 {
        unsafe { KillTimer(std::ptr::null_mut(), timer) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "10.0.0.2:27015";

    fn view(signon: i32, attempts: i32, address: &str) -> View<'_> {
        View {
            signon,
            attempts,
            address: Some(address),
        }
    }

    #[test]
    fn a_join_cut_short_is_made_again() {
        let (mut join, start) = (None, Instant::now());
        assert_eq!(step(&mut join, &view(1, 1, HOST), true, start), None);
        assert_eq!(step(&mut join, &view(0, 1, HOST), true, start), None);
        let later = start + PAUSE;
        assert_eq!(
            step(&mut join, &view(0, 1, HOST), true, later),
            Some(HOST.into())
        );
        step(&mut join, &view(1, 1, HOST), false, later);
        step(&mut join, &view(6, 0, "localhost"), false, later);
        assert_eq!(
            step(&mut join, &view(6, 0, "localhost"), false, later + PAUSE),
            Some(HOST.into())
        );
    }

    #[test]
    fn a_server_that_forgot_the_guest_is_asked_again() {
        let (mut join, now) = (None, Instant::now());
        let mut looks = 0;
        while step(&mut join, &view(CONNECTED, 4, HOST), false, now).is_none() {
            looks += 1;
            assert!(looks < 100);
        }
        assert_eq!(looks, SILENT);
        assert_eq!(step(&mut join, &view(3, 4, HOST), false, now), None);
        assert_eq!(join.map(|join| join.silent), Some(0));
    }

    #[test]
    fn it_gives_up_in_time() {
        let (mut join, mut now, mut made) = (None, Instant::now(), 0);
        for _ in 0..10 {
            step(&mut join, &view(1, 1, HOST), true, now);
            step(&mut join, &view(0, 1, HOST), true, now);
            now += PAUSE;
            made += u32::from(step(&mut join, &view(0, 1, HOST), true, now).is_some());
            if join.is_none() {
                break;
            }
        }
        assert_eq!(made, RETRIES);
    }

    #[test]
    fn a_host_who_loads_for_long_is_followed() {
        let now = Instant::now();
        let mut join = Some(Join {
            address: HOST.into(),
            retries: 0,
            lost: None,
            cut: true,
            silent: 0,
            follow: Some(now + FOLLOW),
            asked: 0,
        });
        let mut time = now;
        for _ in 0..8 {
            step(&mut join, &view(1, 4, HOST), false, time);
            assert_eq!(step(&mut join, &view(0, 4, HOST), false, time), None);
            time += PAUSE;
            let again = step(&mut join, &view(0, 4, HOST), false, time);
            assert_eq!(again, Some(HOST.into()));
        }
        step(&mut join, &view(1, 1, HOST), false, time);
        step(&mut join, &view(0, 1, HOST), false, time);
        assert_eq!(
            step(&mut join, &view(0, 1, HOST), false, time + PAUSE),
            None
        );
        assert_eq!(join, None);
    }

    #[test]
    fn a_guest_without_a_game_goes_to_the_menu_once() {
        let now = Instant::now();
        let mut drift = Drift {
            guest: false,
            since: None,
        };
        assert!(!drift.step(&view(0, 0, HOST), false, now));
        assert!(!drift.step(&view(0, 0, HOST), false, now + ADRIFT));
        drift.step(&view(6, 1, HOST), false, now);
        assert!(!drift.step(&view(0, 1, HOST), false, now));
        assert!(!drift.step(&view(1, 1, HOST), false, now + ADRIFT));
        assert!(!drift.step(&view(0, 1, HOST), false, now + ADRIFT));
        assert!(drift.step(&view(0, 1, HOST), false, now + ADRIFT * 2));
        assert!(!drift.step(&view(0, 1, HOST), false, now + ADRIFT * 4));
        drift.step(&view(6, 1, HOST), false, now);
        drift.step(&view(0, 1, HOST), true, now);
        assert!(!drift.step(&view(0, 1, HOST), false, now + ADRIFT));
    }

    #[test]
    fn other_endings_are_left_alone() {
        let now = Instant::now();
        for (signon, attempts, blamed) in [(SPAWNED, 1, true), (1, UNANSWERED, true), (1, 1, false)]
        {
            let mut join = None;
            step(&mut join, &view(1, 1, HOST), blamed, now);
            step(&mut join, &view(signon, attempts, HOST), blamed, now);
            step(&mut join, &view(0, attempts, HOST), blamed, now);
            let again = step(&mut join, &view(0, attempts, HOST), blamed, now + PAUSE);
            assert_eq!((again, join), (None, None));
        }
        let mut menu = None;
        step(&mut menu, &view(3, 1, "localhost"), true, now);
        assert_eq!(menu, None);
    }
}
