//! Keeps the level from shutting between the players. In many places a door
//! closes or a tunnel caves in right behind whoever walks through a trigger. In
//! co-op these triggers wait until all have gone through, and a lift that never
//! comes back waits until all are in it.

use super::player::{self, HOST, PLAYERS, Vector};
use super::{Edit, signal};
use crate::{Ptr, command::method, console::log, session};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// server.dll 6905: CBaseTrigger::PassesTriggerFilters, in the vtables of
// CTriggerMultiple and CTriggerOnce, and CTriggerMultiple::MultiTouch.
const PASSES: usize = 0x0022_EA90;
const PASSES_SLOT: usize = 0x33C;
const MULTIPLE: usize = 0x0059_637C;
const ONCE: usize = 0x0059_8F74;
const MULTI_TOUCH: usize = 0x0022_CC60;
const START_TOUCH: usize = 0x198 / 4;
const END_TOUCH: usize = 0x1A0 / 4;
// CBaseEntity::m_iHammerID, the number an entity has in the map editor.
const HAMMER_ID: usize = 0x204;
// The bounds of an entity, from its origin.
const MINS: usize = 0xE8 + 0x08;
const MAXS: usize = 0xE8 + 0x14;

static MULTIPLE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ONCE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Passes = unsafe extern "thiscall" fn(Ptr, Ptr) -> bool;
type Touch = unsafe extern "thiscall" fn(Ptr, Ptr);

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        MULTIPLE + PASSES_SLOT,
        PASSES,
        || multiple_passes as *const () as usize,
        &MULTIPLE_ORIGINAL,
    ),
    Edit::hook(
        ONCE + PASSES_SLOT,
        PASSES,
        || once_passes as *const () as usize,
        &ONCE_ORIGINAL,
    ),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Rule {
    // All have gone through.
    Through,
    // All are inside at the same time.
    Inside,
}
use Rule::{Inside, Through};

// From the maps: every trigger that shuts something behind the player for good.
#[rustfmt::skip]
const TRIGGERS: &[(&str, i32, Rule)] = &[
    // Flood door
    ("infra_c3_m1", 3_285_589, Through),
    ("infra_c3_m3", 4_512_301, Inside),
    // The floor gives way under the sewer entrance
    ("infra_c5_m2_", 7_431_182, Through),
    // Two collapses, two flood doors
    ("infra_c5_m2b", 14_563_980, Through),
    ("infra_c5_m2b", 14_567_706, Through),
    ("infra_c5_m2b", 14_396_884, Through),
    ("infra_c5_m2b", 14_008_965, Through),
    ("infra_c5_m2b", 13_858_294, Through),
    ("infra_c5_m2b", 13_762_201, Through),
    ("infra_c6_m1", 15_639_832, Through),
    // The flooding corridor
    ("infra_c6_m4", 187_661, Through),
    // The collapsing tunnel and the doors at both ends
    ("infra_c6_m5", 5_872_461, Through),
    ("infra_c6_m5", 3_820_929, Through),
    ("infra_c6_m5", 5_657_204, Through),
    ("infra_c6_m6", 284_630, Through),
    // The trap with the dynamite, and the tunnel after it
    ("infra_c7_m1_", 879_002, Through),
    ("infra_c7_m1_", 729, Through),
    // The gate, and the flood wave
    ("infra_c7_m3", 7_035_365, Through),
    ("infra_c7_m3", 625_720, Through),
    // The shack that is lifted away
    ("infra_c7_m4", 1_073_516, Through),
    // The falling lift, and the door after it
    ("infra_c8_m1", 1_803_083, Through),
    ("infra_c8_m1", 1_427_651, Through),
    ("infra_c8_m3", 3_282_101, Through),
    // The booth at the border
    ("infra_c9_m1", 3_177_856, Inside),
    ("infra_c9_m2", 2_933_760, Through),
    ("infra_c9_m5", 2_469_668, Through),
    // The rod room, the button in the lift, and leaving the lift
    ("infra_c10_m2", 948_106, Through),
    ("infra_c10_m2", 2_449_530, Inside),
    ("infra_c10_m2", 1_148_090, Through),
    ("infra_c10_m2", 1_753_826, Through),
    ("infra_c10_m2", 1_676_013, Through),
    ("infra_c10_m3", 482_164, Inside),
];

// Someone inside touches the trigger with every command they send.
const TOUCHING: Duration = Duration::from_millis(300);

fn rule(map: &[u8], id: i32) -> Option<Rule> {
    TRIGGERS
        .iter()
        .find(|(start, wanted, _)| {
            *wanted == id
                && map
                    .get(..start.len())
                    .is_some_and(|map| map.eq_ignore_ascii_case(start.as_bytes()))
        })
        .map(|found| found.2)
}

// The box of a trigger and which way leads through it, both as the trigger sees
// them. Some hang on a crane or ride in a lift.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Way {
    middle: Vector,
    along: Vector,
}

impl Way {
    // Through a thin one across a passage it is the short way, otherwise it is
    // the direction in which the first player came in.
    fn new(mins: Vector, maxs: Vector, from: Vector) -> Way {
        let middle: Vector = std::array::from_fn(|i| (mins[i] + maxs[i]) * 0.5);
        let [x, y]: [f32; 2] = std::array::from_fn(|i| maxs[i] - mins[i]);
        let in_by: [f32; 2] = std::array::from_fn(|i| middle[i] - from[i]);
        let along = if x * 2.0 < y {
            [in_by[0].signum(), 0.0, 0.0]
        } else if y * 2.0 < x {
            [0.0, in_by[1].signum(), 0.0]
        } else {
            [in_by[0], in_by[1], 0.0]
        };
        Way { middle, along }
    }

    fn beyond(&self, at: Vector) -> bool {
        (0..2)
            .map(|i| (at[i] - self.middle[i]) * self.along[i])
            .sum::<f32>()
            > 0.0
    }
}

#[derive(Clone, Copy, Default)]
struct Visit {
    touched: Option<Instant>,
    through: bool,
}

// Who is in the game and alive.
type Present = [bool; PLAYERS];

struct Gate {
    trigger: u32,
    rule: Rule,
    way: Way,
    visits: [Visit; PLAYERS],
    open: bool,
}

impl Gate {
    fn inside(&self, who: usize, now: Instant) -> bool {
        self.visits[who]
            .touched
            .is_some_and(|last| now.duration_since(last) < TOUCHING)
    }

    // Whether the trigger may go off for this player, who touches it now.
    fn touch(&mut self, who: usize, present: Present, now: Instant) -> bool {
        self.visits[who].touched = Some(now);
        let others = || (0..PLAYERS).filter(|&other| other != who && present[other]);
        match self.rule {
            Inside => others().all(|other| self.inside(other, now)),
            Through => {
                self.open |=
                    others().all(|other| self.visits[other].through || self.inside(other, now));
                self.open
            }
        }
    }

    // Notes where someone went after they were in it.
    fn left(&mut self, who: usize, at: Vector, now: Instant) {
        if self.visits[who].touched.is_some() && !self.inside(who, now) {
            self.visits[who] = Visit {
                touched: None,
                through: self.way.beyond(at),
            };
        }
    }

    // Someone who died comes back beside the others. Returns who can set it off if
    // that leaves everybody on the far side.
    fn settle(&mut self, present: Present) -> Option<usize> {
        for (visit, _) in self
            .visits
            .iter_mut()
            .zip(present)
            .filter(|(_, here)| !here)
        {
            *visit = Visit::default();
        }
        let mut here = (0..PLAYERS).filter(|&who| present[who]);
        let first = here.clone().next()?;
        let all = self.rule == Through && !self.open && here.all(|who| self.visits[who].through);
        self.open |= all;
        all.then_some(first)
    }
}

static GATES: Mutex<Vec<Gate>> = Mutex::new(Vec::new());

pub(super) fn begin() {
    if let Ok(mut gates) = GATES.lock() {
        gates.clear();
    }
}

unsafe fn passes(trigger: Ptr, entity: Ptr, original: &AtomicUsize) -> bool {
    let stock: Passes = unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    unsafe {
        if !stock(trigger, entity) {
            return false;
        }
        if !session::coop_active() {
            return true;
        }
        signal::touch(trigger, entity);
        all_there(trigger, entity)
    }
}

unsafe extern "thiscall" fn multiple_passes(trigger: Ptr, entity: Ptr) -> bool {
    unsafe { passes(trigger, entity, &MULTIPLE_ORIGINAL) }
}

unsafe extern "thiscall" fn once_passes(trigger: Ptr, entity: Ptr) -> bool {
    unsafe { passes(trigger, entity, &ONCE_ORIGINAL) }
}

// Someone who is out of the game or dead is not waited for.
unsafe fn present(slot: usize) -> Option<Ptr> {
    unsafe { player::connected(slot) }.filter(|&p| unsafe { player::alive(p) })
}

unsafe fn everyone() -> Present {
    std::array::from_fn(|who| unsafe { present(HOST + who) }.is_some())
}

unsafe fn all_there(trigger: Ptr, entity: Ptr) -> bool {
    let id = unsafe { *trigger.byte_add(HAMMER_ID).cast::<i32>() };
    let Some(rule) = rule(unsafe { player::map() }.to_bytes(), id) else {
        return true;
    };
    let slot = unsafe { player::slot_of_entity(entity) };
    let here = unsafe { everyone() };
    if slot == 0 || (0..PLAYERS).all(|who| who == slot - HOST || !here[who]) {
        return true;
    }
    let handle = unsafe { player::handle(trigger) };
    let Ok(mut gates) = GATES.lock() else {
        return true;
    };
    let index = gates
        .iter()
        .position(|gate| gate.trigger == handle)
        .unwrap_or_else(|| {
            let corner = |offset| unsafe { *trigger.byte_add(offset).cast::<Vector>() };
            let from = unsafe { player::seen_from(trigger, player::origin(entity)) };
            gates.push(Gate {
                trigger: handle,
                rule,
                way: Way::new(corner(MINS), corner(MAXS), from),
                visits: [Visit::default(); PLAYERS],
                open: false,
            });
            log(&format!("together: trigger {id} waits for everyone"));
            gates.len() - 1
        });
    let gate = &mut gates[index];
    let before = gate.open;
    let passes = gate.touch(slot - HOST, here, Instant::now());
    if gate.open && !before {
        log(&format!("together: everyone is through trigger {id}"));
    }
    passes
}

pub(super) unsafe fn frame() {
    let now = Instant::now();
    let mut due = Vec::new();
    {
        let Ok(mut gates) = GATES.lock() else { return };
        for gate in gates.iter_mut().filter(|gate| !gate.open) {
            let Some(trigger) = (unsafe { player::from_handle(gate.trigger) }) else {
                continue;
            };
            for slot in player::slots() {
                if let Some(player) = unsafe { present(slot) } {
                    let at = unsafe { player::seen_from(trigger, player::origin(player)) };
                    gate.left(slot - HOST, at, now);
                }
            }
            if let Some(who) = gate.settle(unsafe { everyone() }) {
                due.push((gate.trigger, HOST + who));
            }
        }
    }
    for (trigger, slot) in due {
        let there = unsafe { (player::from_handle(trigger), present(slot)) };
        if let (Some(trigger), Some(player)) = there {
            unsafe { set_off(trigger, player) };
        }
    }
}

// For someone who has already gone through.
unsafe fn set_off(trigger: Ptr, player: Ptr) {
    let Some(base) = player::server() else { return };
    log("together: a trigger goes off without someone");
    unsafe {
        let start: Touch = std::mem::transmute(method(trigger, START_TOUCH));
        let touch: Touch = std::mem::transmute(base + MULTI_TOUCH);
        let end: Touch = std::mem::transmute(method(trigger, END_TOUCH));
        start(trigger, player);
        touch(trigger, player);
        end(trigger, player);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(rule: Rule) -> Gate {
        Gate {
            trigger: 1,
            rule,
            way: Way::new([-3.0, -50.0, 0.0], [3.0, 50.0, 100.0], [-20.0, 30.0, 0.0]),
            visits: [Visit::default(); PLAYERS],
            open: false,
        }
    }

    fn later(now: Instant) -> Instant {
        now + Duration::from_secs(1)
    }

    #[test]
    fn only_the_right_trigger_of_the_right_map_waits() {
        assert_eq!(rule(b"infra_c7_m1_servicetunnel", 729), Some(Through));
        assert_eq!(rule(b"INFRA_c7_m1_servicetunnel", 729), Some(Through));
        assert_eq!(rule(b"infra_c7_m1b_skyscraper", 729), None);
        assert_eq!(rule(b"infra_c7_m1_servicetunnel", 730), None);
    }

    const TWO: Present = [true, true, false, false];
    const FOUR: Present = [true; PLAYERS];
    const FAR: Vector = [25.0, 0.0, 0.0];

    #[test]
    fn goes_off_with_the_last_to_pass() {
        let (mut gate, now) = (gate(Through), Instant::now());
        for who in [0, 2, 3] {
            assert!(!gate.touch(who, FOUR, now));
            gate.left(who, FAR, later(now));
            assert!(gate.visits[who].through);
            assert_eq!(gate.settle(FOUR), None);
        }
        assert!(gate.touch(1, FOUR, later(now)));
    }

    #[test]
    fn whoever_turned_back_has_not_passed() {
        let (mut gate, now) = (gate(Through), Instant::now());
        assert!(!gate.touch(0, TWO, now));
        gate.left(0, [-25.0, 0.0, 0.0], later(now));
        assert!(!gate.touch(1, TWO, later(now)));
        // Neither has someone who comes back from the other side.
        let (after, end) = (later(later(now)), later(later(later(now))));
        gate.left(1, FAR, after);
        assert!(gate.visits[1].through);
        assert!(!gate.touch(1, TWO, after));
        gate.left(1, [-25.0, 0.0, 0.0], end);
        assert!(!gate.visits[1].through);
    }

    #[test]
    fn a_lift_waits_for_all_at_once() {
        let (mut gate, now) = (gate(Inside), Instant::now());
        assert!(!gate.touch(0, TWO, now));
        assert!(!gate.touch(1, TWO, later(now)));
        assert!(!gate.touch(0, FOUR, later(now)));
        assert!(gate.touch(0, TWO, later(now)));
    }

    #[test]
    fn death_brings_the_others_through() {
        let (mut gate, now) = (gate(Through), Instant::now());
        gate.touch(0, TWO, now);
        gate.left(0, FAR, later(now));
        assert_eq!(gate.settle(TWO), None);
        assert_eq!(gate.settle([true, false, false, false]), Some(0));
        assert_eq!(gate.settle([true, false, false, false]), None);
    }
}
