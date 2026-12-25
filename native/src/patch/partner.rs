//! What a computer makes of the other player. The game was made for one, and so
//! took anyone's injury for that of the person in front of the screen. It also
//! never had to bring anyone back to life, or to stand on what moves.

use super::Edit;
use super::entities;
use crate::{Ptr, command::method};
use std::sync::atomic::{AtomicUsize, Ordering};

// client.dll 6905: C_INFRA_Player::PostDataUpdate and that of its base class.
const UPDATED: usize = 0x001B_2A40;
const BASE_UPDATED: usize = 0x001E_8630;
// The interface for it sits this far into the player.
const NETWORKABLE: usize = 8;
// C_BaseEntity::EstimateAbsVelocity
const VELOCITY: usize = 0x0003_C160;
const VELOCITY_SLOT: usize = 0x228 / 4;
// CPortalPlayerAnimState::Update and ClearAnimationState
const ANIMATE: usize = 0x0022_0980;
const CLEAR: usize = 0x0022_0830;
const ANIMATED_PLAYER: usize = 0xF4;
const DYING: usize = 0xA7;

const LOCAL: usize = 0x19E8;
const LIFE: usize = 0x357;
// m_hGroundEntity and m_pMoveParent
const GROUND: usize = 0x144;
const PARENT: usize = 0x3F8;
// Slower than this on a moving floor is only the two not quite in step.
const STANDING: f32 = 12.0;

static UPDATED_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static VELOCITY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ANIMATE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Vector = [f32; 3];
type Updated = unsafe extern "thiscall" fn(Ptr, i32);
type Velocity = unsafe extern "thiscall" fn(Ptr, *mut Vector);
type Animate = unsafe extern "thiscall" fn(Ptr, f32, f32);

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x004E_0A50,
        UPDATED,
        || updated as *const () as usize,
        &UPDATED_ORIGINAL,
    ),
    Edit::hook(
        0x004E_0D54,
        VELOCITY,
        || velocity as *const () as usize,
        &VELOCITY_ORIGINAL,
    ),
    Edit::hook(
        0x0050_0628,
        ANIMATE,
        || animate as *const () as usize,
        &ANIMATE_ORIGINAL,
    ),
];

unsafe fn byte(object: Ptr, offset: usize) -> u8 {
    unsafe { *object.byte_add(offset).cast::<u8>() }
}

// On any loss of health this shows the pain on this screen.
unsafe extern "thiscall" fn updated(this: Ptr, kind: i32) {
    let address = UPDATED_ORIGINAL.load(Ordering::Acquire);
    let local = unsafe { byte(this.byte_sub(NETWORKABLE), LOCAL) } != 0;
    let run = if local {
        address
    } else {
        address - UPDATED + BASE_UPDATED
    };
    let run: Updated = unsafe { std::mem::transmute(run) };
    unsafe { run(this, kind) };
}

// How someone moves over the floor they stand on.
fn over_floor(own: Vector, floor: Vector) -> Vector {
    let moves = floor.iter().any(|v| v.abs() > 1.0);
    if !moves {
        return own;
    }
    let walk: Vector = std::array::from_fn(|i| own[i] - floor[i]);
    if walk[0].hypot(walk[1]) < STANDING {
        [0.0; 3]
    } else {
        walk
    }
}

// Only the animations ask another player for this.
unsafe extern "thiscall" fn velocity(this: Ptr, out: *mut Vector) {
    let address = VELOCITY_ORIGINAL.load(Ordering::Acquire);
    let run: Velocity = unsafe { std::mem::transmute(address) };
    unsafe { run(this, out) };
    if unsafe { byte(this, LOCAL) } != 0 {
        return;
    }
    let base = address - VELOCITY;
    let Some(mut floor) = (unsafe { entities::from_handle(base, this, GROUND) }) else {
        return;
    };
    // Bounded, in case two ever hang on each other.
    for _ in 0..16 {
        match unsafe { entities::from_handle(base, floor, PARENT) } {
            Some(parent) => floor = parent,
            None => break,
        }
    }
    if floor == this {
        return;
    }
    let mut moved = [0.0; 3];
    unsafe {
        let ask: Velocity = std::mem::transmute(method(floor, VELOCITY_SLOT));
        ask(floor, &raw mut moved);
        *out = over_floor(*out, moved);
    }
}

// Someone who died is taken for dying until told otherwise, which a respawn in
// co-op does not do. They would glide along without moving a leg.
unsafe extern "thiscall" fn animate(this: Ptr, yaw: f32, pitch: f32) {
    let address = ANIMATE_ORIGINAL.load(Ordering::Acquire);
    let player = unsafe { *this.byte_add(ANIMATED_PLAYER).cast::<Ptr>() };
    if !player.is_null() && unsafe { byte(player, LIFE) == 0 && byte(this, DYING) != 0 } {
        type Clear = unsafe extern "thiscall" fn(Ptr);
        let clear: Clear = unsafe { std::mem::transmute(address - ANIMATE + CLEAR) };
        unsafe { clear(this) };
    }
    let run: Animate = unsafe { std::mem::transmute(address) };
    unsafe { run(this, yaw, pitch) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_walks_by_standing_on_a_train() {
        let train = [200.0, 0.0, 5.0];
        assert_eq!(over_floor([196.0, 3.0, 5.0], train), [0.0; 3]);
        assert_eq!(over_floor([320.0, 0.0, 5.0], train), [120.0, 0.0, 0.0]);
        // On firm ground nothing changes, however slow.
        assert_eq!(over_floor([4.0, 0.0, 0.0], [0.0; 3]), [4.0, 0.0, 0.0]);
    }
}
