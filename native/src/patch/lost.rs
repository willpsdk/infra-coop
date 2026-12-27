use super::held;
use super::player;
use crate::console::log;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const HAMMER_ID: usize = 0x204;
const DISABLED: usize = 0x3D8;
const NONE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ends {
    WithADeath,
    AtOnce,
    AtOnceNorthOf(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Lost {
    No,
    UntilADeath,
    Now,
}

const PLACES: &[(&str, i32, Ends)] = &[
    ("infra_c2_m1", 6_407_038, Ends::WithADeath),
    ("infra_c3_m3", 4_802_776, Ends::AtOnce),
    ("infra_c3_m4", 5_369_726, Ends::AtOnceNorthOf(-2888.0)),
];

static DEADLY: AtomicU32 = AtomicU32::new(NONE);
static LOOKED: AtomicBool = AtomicBool::new(false);
static SAID: AtomicBool = AtomicBool::new(false);

pub(super) fn begin() {
    DEADLY.store(NONE, Ordering::Release);
    LOOKED.store(false, Ordering::Release);
    SAID.store(false, Ordering::Release);
}

fn place(map: &[u8]) -> Option<(i32, Ends)> {
    PLACES
        .iter()
        .find(|(start, ..)| {
            map.get(..start.len())
                .is_some_and(|map| map.eq_ignore_ascii_case(start.as_bytes()))
        })
        .map(|&(_, id, ends)| (id, ends))
}

fn verdict(ends: Ends, mut living: impl Iterator<Item = f32>) -> Lost {
    match ends {
        Ends::WithADeath => Lost::UntilADeath,
        Ends::AtOnce => Lost::Now,
        Ends::AtOnceNorthOf(edge) if living.any(|y| y > edge) => Lost::Now,
        Ends::AtOnceNorthOf(_) => Lost::No,
    }
}

unsafe fn look() {
    let (Some(base), Some((id, _))) =
        (player::server(), place(unsafe { player::map() }.to_bytes()))
    else {
        return;
    };
    let deadly = unsafe { held::entities(base) }
        .into_iter()
        .find(|&entity| unsafe { *entity.byte_add(HAMMER_ID).cast::<i32>() } == id);
    if let Some(deadly) = deadly {
        DEADLY.store(unsafe { player::handle(deadly) }, Ordering::Release);
    }
}

pub(super) unsafe fn state() -> Lost {
    if !LOOKED.swap(true, Ordering::AcqRel) {
        unsafe { look() };
    }
    let deadly = unsafe { player::from_handle(DEADLY.load(Ordering::Acquire)) };
    let on = deadly.is_some_and(|deadly| !unsafe { *deadly.byte_add(DISABLED).cast::<bool>() });
    let Some((_, ends)) = place(unsafe { player::map() }.to_bytes()).filter(|_| on) else {
        return Lost::No;
    };
    let living = unsafe { player::everyone() }
        .filter(|&(_, player)| unsafe { player::alive(player) })
        .map(|(_, player)| unsafe { player::origin(player) }[1]);
    let lost = verdict(ends, living);
    if lost != Lost::No && !SAID.swap(true, Ordering::AcqRel) {
        log("lost: no more checkpoints until the last one is loaded");
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dam_and_the_raft_can_be_lost() {
        let id = |map| place(map).map(|(id, _)| id);
        assert_eq!(id(b"INFRA_c2_m1_reserve1"), Some(6_407_038));
        assert_eq!(id(b"infra_c3_m3_tunnel3"), Some(4_802_776));
        assert_eq!(id(b"infra_c3_m4_tunnel4"), Some(5_369_726));
        assert_eq!(place(b"infra_c2_m2_reserve2"), None);
        assert_eq!(place(b""), None);
    }

    #[test]
    fn a_raft_that_breaks_past_the_river_is_no_loss() {
        let river = Ends::AtOnceNorthOf(-2888.0);
        assert_eq!(verdict(river, [-4790.0, 500.0].into_iter()), Lost::Now);
        assert_eq!(verdict(river, [-4790.0, -4800.0].into_iter()), Lost::No);
        assert_eq!(verdict(Ends::AtOnce, [0.0].into_iter()), Lost::Now);
        assert_eq!(
            verdict(Ends::WithADeath, [0.0].into_iter()),
            Lost::UntilADeath
        );
    }
}
