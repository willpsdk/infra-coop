//! Keeps animations smooth. The game moves props, doors and characters on in
//! their animations ten times a second and blends over the gaps when it draws
//! them. The network settings for co-op shorten that blending to well below a
//! tenth of a second, so everything animated froze for half of the time.

use super::Edit;
use crate::Ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

// client.dll 6905: C_BaseEntity::GetInterpolationAmount.
const AMOUNT: usize = 0x0003_8400;
// m_bSimulatedEveryTick, m_bAnimatedEveryTick
const SIMULATED: usize = 0xA2E;
const ANIMATED: usize = 0xA2F;
// LATCH_ANIMATION_VAR
const ANIMATION: i32 = 1;
// A tenth of a second and one more tick.
const GAP: f32 = 0.11;
// Up to two ticks: the game does not blend this one at all, like the player
// that belongs to this computer.
const NONE: f32 = 0.018;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Amount = unsafe extern "thiscall" fn(Ptr, i32) -> f32;

// Where a variable starts to be blended, and where that is worked out again.
pub(super) const EDITS: &[Edit] = &[
    Edit::call(
        0x0003_DC81,
        AMOUNT,
        || amount as *const () as usize,
        &ORIGINAL,
    ),
    Edit::call(
        0x0003_926A,
        AMOUNT,
        || amount as *const () as usize,
        &ORIGINAL,
    ),
];

fn long_enough(usual: f32, every_tick: bool) -> f32 {
    if every_tick || usual < NONE {
        usual
    } else {
        usual.max(GAP)
    }
}

unsafe extern "thiscall" fn amount(entity: Ptr, kind: i32) -> f32 {
    let original: Amount = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    let usual = unsafe { original(entity, kind) };
    let flag = if kind & ANIMATION != 0 {
        ANIMATED
    } else {
        SIMULATED
    };
    long_enough(usual, unsafe { *entity.cast::<u8>().add(flag) } != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_slow_animations_are_blended_longer() {
        // A door, and the partner.
        assert_eq!(long_enough(0.042, false), GAP);
        assert_eq!(long_enough(0.042, true), 0.042);
        // The own player, one or two ticks behind.
        assert_eq!(long_enough(1.0 / 60.0, false), 1.0 / 60.0);
        // Someone who chose to blend for longer.
        assert_eq!(long_enough(0.2, false), 0.2);
    }
}
