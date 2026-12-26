//! Shows the other players on a ride. Their body stands in the still copy of the cabin,
//! so it is drawn where their own `point_viewproxy` looks out of the moving one.
//! The server marks that view with its player as the owner (see `ride`).

use super::player::{self, PLAYERS};
use super::{Edit, client_base, entities};
use crate::{Ptr, command::method};
use std::cell::UnsafeCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

type Vec3 = [f32; 3];
type Get = unsafe extern "thiscall" fn(Ptr) -> *const Vec3;
type EyePosition = unsafe extern "thiscall" fn(Ptr, *mut Vec3) -> *mut Vec3;
type Invalidate = unsafe extern "thiscall" fn(Ptr, i32);
type Mark = unsafe extern "thiscall" fn(Ptr);

// client.dll 6905.
const RENDER_ORIGIN: usize = 0x001E_59A0;
const RENDER_ANGLES: usize = 0x001E_5D00;
const VIEW_PROXY: usize = 0x004E_4C14;
const EYE_POSITION: usize = 0x0021_54F0;
const EYE_ANGLES: usize = 0x001E_46C0;
const INVALIDATE: usize = 0x0000_DDE0;
const MARK_DIRTY: usize = 0x0003_56F0;
// C_BaseEntity
const ABS_ORIGIN: usize = 10;
const ABS_ANGLES: usize = 11;
const OWNER: usize = 0x140;
const MOVED_AND_TURNED: i32 = 1 | 2;
// How much of a new angle is taken over each frame, and when all of it.
const SMOOTH: f32 = 0.15;
const JUMP: f32 = 30.0;

#[derive(Clone, Copy)]
struct Seat {
    player: usize,
    // Where the player really is, and where they seem to be.
    still: Vec3,
    eyes: Vec3,
    angles: Vec3,
    // How far the moving cabin is turned from the still one.
    turn: f32,
}

static SEATS: Mutex<Vec<Seat>> = Mutex::new(Vec::new());
static ORIGINALS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x004E_0A74 + 4,
        RENDER_ORIGIN,
        || render_origin as *const () as usize,
        &ORIGINALS[0],
    ),
    Edit::hook(
        0x004E_0A74 + 8,
        RENDER_ANGLES,
        || render_angles as *const () as usize,
        &ORIGINALS[1],
    ),
];

fn half_turn(angle: f32) -> f32 {
    (angle + 180.0).rem_euclid(360.0) - 180.0
}

fn follow(turn: f32, wanted: f32) -> f32 {
    let off = half_turn(wanted - turn);
    if off.abs() > JUMP {
        wanted
    } else {
        half_turn(turn + off * SMOOTH)
    }
}

impl Seat {
    fn place(&self, point: Vec3) -> Vec3 {
        let [x, y, z] = std::array::from_fn(|i| point[i] - self.still[i]);
        let (sin, cos) = self.turn.to_radians().sin_cos();
        [
            self.eyes[0] + x * cos - y * sin,
            self.eyes[1] + x * sin + y * cos,
            self.eyes[2] + z,
        ]
    }
}

fn seat(player: Ptr) -> Option<Seat> {
    let seats = SEATS.lock().ok()?;
    seats
        .iter()
        .find(|seat| seat.player == player as usize)
        .copied()
}

// What another player looks out of, and in which direction.
pub(super) fn view(player: Ptr) -> Option<(Vec3, Vec3)> {
    seat(player).map(|seat| (seat.eyes, seat.angles))
}

unsafe fn get(entity: Ptr, slot: usize) -> Vec3 {
    let get: Get = unsafe { std::mem::transmute(method(entity, slot)) };
    unsafe { *get(entity) }
}

unsafe fn view_of(base: usize, player: Ptr) -> Option<Ptr> {
    let owner = unsafe { player::handle(player) };
    unsafe { entities::all(base) }.find(|&entity| unsafe {
        *entity.cast::<usize>() == base + VIEW_PROXY
            && *entity.byte_add(OWNER).cast::<u32>() == owner
    })
}

// Once a frame for each of the others, after everything has moved.
pub(super) unsafe fn frame(player: Ptr) {
    let Some(base) = client_base() else { return };
    let before = seat(player);
    let now = unsafe { view_of(base, player) }.map(|proxy| unsafe {
        let position: EyePosition = std::mem::transmute(base + EYE_POSITION);
        let facing: Get = std::mem::transmute(base + EYE_ANGLES);
        let mut still = [0.0; 3];
        position(player, &mut still);
        let angles = get(proxy, ABS_ANGLES);
        let wanted = half_turn(angles[1] - (*facing(player))[1]);
        Seat {
            player: player as usize,
            still,
            eyes: get(proxy, ABS_ORIGIN),
            angles,
            turn: before.map_or(wanted, |before| follow(before.turn, wanted)),
        }
    });
    if let Ok(mut seats) = SEATS.lock() {
        // The oldest belong to players who left while they were on one.
        seats.retain(|seat| seat.player != player as usize);
        seats.truncate(PLAYERS);
        seats.splice(0..0, now);
    }
    if before.is_some() || now.is_some() {
        unsafe { moved(base, player) };
    }
}

// Has it drawn somewhere else, although it has not moved as far as the game knows.
unsafe fn moved(base: usize, entity: Ptr) {
    unsafe {
        let invalidate: Invalidate = std::mem::transmute(base + INVALIDATE);
        invalidate(entity, MOVED_AND_TURNED);
        let mark: Mark = std::mem::transmute(base + MARK_DIRTY);
        mark(entity);
    }
}

struct Answer(UnsafeCell<Vec3>);

// Only the main thread sets it, and what it is set to is the same for a frame.
unsafe impl Sync for Answer {}

static ORIGIN: Answer = Answer::new();
static ANGLES: Answer = Answer::new();

impl Answer {
    const fn new() -> Self {
        Self(UnsafeCell::new([0.0; 3]))
    }

    fn give(&self, value: Vec3) -> *const Vec3 {
        unsafe { self.0.get().write(value) };
        self.0.get()
    }
}

// Both are called through the part of the player that can be drawn.
unsafe fn body(part: Ptr) -> Ptr {
    unsafe { part.byte_sub(4) }
}

unsafe fn original(which: usize, part: Ptr) -> *const Vec3 {
    let get: Get = unsafe { std::mem::transmute(ORIGINALS[which].load(Ordering::Acquire)) };
    unsafe { get(part) }
}

unsafe extern "thiscall" fn render_origin(part: Ptr) -> *const Vec3 {
    let stock = unsafe { original(0, part) };
    match seat(unsafe { body(part) }) {
        Some(seat) => ORIGIN.give(seat.place(unsafe { *stock })),
        None => stock,
    }
}

unsafe extern "thiscall" fn render_angles(part: Ptr) -> *const Vec3 {
    let stock = unsafe { original(1, part) };
    match seat(unsafe { body(part) }) {
        Some(seat) => {
            let [pitch, yaw, roll] = unsafe { *stock };
            ANGLES.give([pitch, half_turn(yaw + seat.turn), roll])
        }
        None => stock,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_keeps_its_place_in_the_turned_cabin() {
        let seat = Seat {
            player: 0,
            still: [100.0, 0.0, 64.0],
            eyes: [-500.0, 20.0, -936.0],
            angles: [0.0; 3],
            turn: 90.0,
        };
        let feet = seat.place([110.0, 0.0, 0.0]);
        for (got, wanted) in feet.into_iter().zip([-500.0, 30.0, -1000.0]) {
            assert!((got - wanted).abs() < 0.001);
        }
    }

    #[test]
    fn a_turn_takes_the_short_way() {
        assert!((follow(179.0, -179.0) - 179.3).abs() < 0.001);
        assert_eq!(follow(0.0, 90.0), 90.0);
    }
}
