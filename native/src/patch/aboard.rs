//! A lift waits for all players. Whoever presses the button in one while
//! someone is not in it gets the click of a locked button, and it stays there.

use super::player::{self, Vector};
use super::{ride, team};
use crate::{Ptr, console::log, session};
use std::sync::Mutex;
use std::time::{Duration, Instant};

// server.dll 6905.
const HAMMER_ID: usize = 0x204;
const MINS: usize = 0xE8 + 0x08;
const MAXS: usize = 0xE8 + 0x14;
// CBaseEntity::m_hGroundEntity
const GROUND: usize = 0x158;
// Someone who stands in a lift may be a little above or below its bounds.
const SLACK: f32 = 24.0;
// Whoever keeps pressing means it.
const INSISTS: u32 = 5;
const SOON: Duration = Duration::from_secs(3);

// From the maps: the buttons inside lifts and trains that leave for good.
#[rustfmt::skip]
const BUTTONS: &[(&str, i32)] = &[
    ("infra_c1_m1_office", 2_104_952),
    ("infra_c1_m1_office", 2_108_409),
    ("infra_c1_m1_office", 2_110_917),
    ("infra_c2_m1", 2_697_179),
    // The lift, and the funicular
    ("infra_c2_m2", 2_441_292),
    ("infra_c2_m2", 8_167_793),
    ("infra_c3_m1", 3_235_613),
    ("infra_c4_m2", 3_901_173),
    ("infra_c4_m3", 267_325),
    // The metro
    ("infra_c6_m2", 15_368_874),
    ("infra_c7_m1b", 4_252_021),
    ("infra_c7_m1_", 3_840_822),
    ("infra_c7_m2", 7_955_109),
    ("infra_c9_m2_tenements", 1_375_266),
    ("infra_c9_m2_tenements", 1_195_223),
    ("infra_c10_m2", 1_262_292),
];

const CARS: &[(&str, i32)] = &[
    ("infra_c1_m1_office", 3_478_565),
    ("infra_c5_m2b", 14_840_039),
    ("infra_c8_m8", 2_825_831),
];
const NEARBY: f32 = 300.0;

fn is_listed(list: &[(&str, i32)], map: &[u8], id: i32) -> bool {
    list.iter().any(|(start, wanted)| {
        *wanted == id
            && map
                .get(..start.len())
                .is_some_and(|map| map.eq_ignore_ascii_case(start.as_bytes()))
    })
}

fn within(at: Vector, mins: Vector, maxs: Vector) -> bool {
    let slack = [0.0, 0.0, SLACK];
    (0..3).all(|i| at[i] >= mins[i] - slack[i] && at[i] <= maxs[i] + slack[i])
}

#[derive(Clone, Copy)]
struct Refused {
    button: u32,
    times: u32,
    last: Instant,
}

static REFUSED: Mutex<Option<Refused>> = Mutex::new(None);

// Counts how often in a row this button was refused. True once that is enough.
fn insists(refused: &mut Option<Refused>, button: u32, now: Instant) -> bool {
    let times = match *refused {
        Some(r) if r.button == button && now.duration_since(r.last) < SOON => r.times + 1,
        _ => 1,
    };
    *refused = (times < INSISTS).then_some(Refused {
        button,
        times,
        last: now,
    });
    times >= INSISTS
}

unsafe fn is_aboard(button: Ptr, partner: Ptr) -> bool {
    unsafe {
        let lift = player::root(button);
        let ground = player::from_handle(*partner.byte_add(GROUND).cast::<u32>());
        if ground.is_some_and(|ground| player::root(ground) == lift)
            || ride::aboard(player::slot_of_entity(partner))
        {
            return true;
        }
        let corner = |offset| *lift.byte_add(offset).cast::<Vector>();
        let at = player::seen_from(lift, player::origin(partner));
        within(at, corner(MINS), corner(MAXS))
    }
}

unsafe fn must_wait(button: Ptr, activator: Ptr) -> bool {
    if !session::coop_active() {
        return false;
    }
    let id = unsafe { *button.byte_add(HAMMER_ID).cast::<i32>() };
    let slot = unsafe { player::slot_of_entity(activator) };
    let map = unsafe { player::map() }.to_bytes();
    let car = is_listed(CARS, map, id);
    if slot == 0 || !car && !is_listed(BUTTONS, map, id) {
        return false;
    }
    let is_here = |other| unsafe {
        if car {
            team::distance(&player::origin(other), &player::origin(activator)) < NEARBY
        } else {
            is_aboard(button, other)
        }
    };
    // Nobody waits for the dead.
    let missing = unsafe { player::others(slot) }
        .any(|(_, other)| unsafe { player::alive(other) } && !is_here(other));
    if !missing {
        return false;
    }
    let button = unsafe { player::handle(button) };
    let insists = REFUSED
        .lock()
        .is_ok_and(|mut refused| insists(&mut refused, button, Instant::now()));
    log(if insists {
        "lift: leaves without everyone"
    } else {
        "lift: waits for everyone"
    });
    !insists
}

// Someone presses a button, which `press` does. It is locked by the byte at `lock`.
pub(super) unsafe fn pressed(button: Ptr, activator: Ptr, lock: usize, press: impl FnOnce()) {
    if !unsafe { must_wait(button, activator) } {
        return press();
    }
    let locked = unsafe { button.byte_add(lock).cast::<bool>() };
    let before = unsafe { locked.replace(true) };
    press();
    unsafe { *locked = before };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lift_buttons_wait() {
        assert!(is_listed(BUTTONS, b"INFRA_c2_m1_reserve1", 2_697_179));
        assert!(!is_listed(BUTTONS, b"infra_c2_m2_reserve2", 2_697_179));
        assert!(is_listed(BUTTONS, b"infra_c7_m1b_skyscraper", 4_252_021));
        assert!(!is_listed(BUTTONS, b"infra_c7_m1_servicetunnel", 4_252_021));
    }

    #[test]
    fn standing_on_the_floor_of_a_lift_counts() {
        let (mins, maxs) = ([-64.0, -64.0, -8.0], [64.0, 64.0, 120.0]);
        assert!(within([10.0, -60.0, 0.0], mins, maxs));
        assert!(within([0.0, 0.0, -20.0], mins, maxs));
        assert!(!within([80.0, 0.0, 0.0], mins, maxs));
        assert!(!within([0.0, 0.0, 200.0], mins, maxs));
    }

    #[test]
    fn a_lift_leaves_for_someone_who_keeps_pressing() {
        let (mut refused, now) = (None, Instant::now());
        for _ in 1..INSISTS {
            assert!(!insists(&mut refused, 1, now));
        }
        assert!(insists(&mut refused, 1, now));
        assert!(!insists(&mut refused, 1, now));
        // Not after a while, and not for another button.
        for _ in 0..INSISTS * 2 {
            assert!(!insists(&mut refused, 1, now + SOON * 2));
            assert!(!insists(&mut refused, 2, now + SOON * 2));
        }
    }
}
