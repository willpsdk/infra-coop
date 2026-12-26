use super::held;
use super::player;
use crate::console::log;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const HAMMER_ID: usize = 0x204;
const DISABLED: usize = 0x3D8;
const NONE: u32 = u32::MAX;

const PLACES: &[(&str, i32)] = &[("infra_c2_m1", 6_407_038)];

static DEADLY: AtomicU32 = AtomicU32::new(NONE);
static LOOKED: AtomicBool = AtomicBool::new(false);
static SAID: AtomicBool = AtomicBool::new(false);

pub(super) fn begin() {
    DEADLY.store(NONE, Ordering::Release);
    LOOKED.store(false, Ordering::Release);
    SAID.store(false, Ordering::Release);
}

fn place(map: &[u8]) -> Option<i32> {
    PLACES
        .iter()
        .find(|(start, _)| {
            map.get(..start.len())
                .is_some_and(|map| map.eq_ignore_ascii_case(start.as_bytes()))
        })
        .map(|&(_, id)| id)
}

unsafe fn look() {
    let (Some(base), Some(id)) = (player::server(), place(unsafe { player::map() }.to_bytes()))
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

pub(super) unsafe fn is_lost() -> bool {
    if !LOOKED.swap(true, Ordering::AcqRel) {
        unsafe { look() };
    }
    let deadly = unsafe { player::from_handle(DEADLY.load(Ordering::Acquire)) };
    let lost = deadly.is_some_and(|deadly| !unsafe { *deadly.byte_add(DISABLED).cast::<bool>() });
    if lost && !SAID.swap(true, Ordering::AcqRel) {
        log("lost: no more checkpoints until the last one is loaded");
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_level_with_the_dam_can_be_lost() {
        assert_eq!(place(b"INFRA_c2_m1_reserve1"), Some(6_407_038));
        assert_eq!(place(b"infra_c2_m2_reserve2"), None);
        assert_eq!(place(b""), None);
    }
}
