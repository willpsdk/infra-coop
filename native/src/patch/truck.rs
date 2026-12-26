//! The truck a map can let someone drive, a `prop_vehicle_driveable`. The game
//! kept the vehicle itself, but no way for a map to put anyone behind the wheel
//! and no limit to how far a driver can turn their head.

use super::{Edit, player};
use crate::{Ptr, Text, command::method, console::log};
use player::Vector;
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// server.dll 6905, the vtable of CPropVehicleDriveable, and CBaseEntity::AcceptInput.
const METHODS: usize = 0x0059_B744;
const ACCEPT_INPUT: usize = 0x000B_C360;
const THINK: usize = 0x0024_4F10;
const FULL_THINK: usize = 0x0028_7930;
// CPropVehicleDriveable: whether someone is on the way in or out, and its
// IDrivableVehicle, of which CanExitVehicle.
const GETTING_IN: usize = 0x6EC;
const GETTING_OUT: usize = 0x6ED;
const DRIVABLE: usize = 0x60C;
const CAN_EXIT: usize = 6;
// CBaseEntity::GetServerVehicle, and IServerVehicle::HandlePassengerEntry and Exit.
const SERVER_VEHICLE: usize = 0x170 / 4;
const PASSENGER_ENTRY: usize = 0x44 / 4;
const PASSENGER_EXIT: usize = 0x48 / 4;
// The outside of the driver's door, as the truck has it: how far to the side,
// from where to where along it and up, and from how far it can be reached.
const DOOR: f32 = -42.0;
const DOOR_LENGTH: (f32, f32) = (-4.0, 46.0);
const DOOR_HEIGHT: (f32, f32) = (14.0, 72.0);
const REACH: f32 = 80.0;
// CBasePlayer::m_hVehicle
const IN_VEHICLE: usize = 0xBC8;

// client.dll 6905, C_PropVehicleDriveable::UpdateViewAngles.
const VIEW_ANGLES: usize = 0x0028_70A0;
// CUserCmd::viewangles, of which the second is the turn to the left.
const YAW: usize = 0xC + 4;
// Vehicles drive along the second axis of their model, a quarter turn from ahead.
const AHEAD: f32 = 90.0;
// Out of the side window, and over the right shoulder.
const LEFT: f32 = 90.0;
const RIGHT: f32 = -170.0;
// How long the way in takes, during which the view is not the driver's to turn.
const WAY_IN: Duration = Duration::from_millis(2200);
// Without a look for this long they have been out of it.
const AWAY: Duration = Duration::from_millis(500);

#[repr(C)]
#[derive(Clone, Copy)]
struct Variant([u32; 5]);

// Nothing: no entity, and no type.
const VOID: Variant = Variant([0, 0, 0, u32::MAX, 0]);

type Input = unsafe extern "thiscall" fn(Ptr, Text, Ptr, Ptr, Variant, i32) -> bool;
type Think = unsafe extern "thiscall" fn(Ptr);
type View = unsafe extern "thiscall" fn(Ptr, Ptr, Ptr);

static INPUT: AtomicUsize = AtomicUsize::new(0);
static VIEW: AtomicUsize = AtomicUsize::new(0);
static SHORT_THINK: AtomicUsize = AtomicUsize::new(0);
// When this ride began, and when its driver last looked anywhere.
static RIDE: Mutex<Option<(Instant, Instant)>> = Mutex::new(None);
// Where the driver looked last, as the bits of an f32.
static LOOKED: AtomicU32 = AtomicU32::new(0);

pub(super) const SERVER_EDITS: &[Edit] = &[
    Edit::hook(
        METHODS + 0xA0,
        ACCEPT_INPUT,
        || input as *const () as usize,
        &INPUT,
    ),
    Edit::hook(
        METHODS + 0xCC,
        THINK,
        || think as *const () as usize,
        &SHORT_THINK,
    ),
];

pub(super) const EDITS: &[Edit] = &[Edit::hook(
    0x0052_4174 + 9 * 4,
    VIEW_ANGLES,
    || view_angles as *const () as usize,
    &VIEW,
)];

unsafe fn tell(truck: Ptr, name: &CStr) {
    let accept: Input = unsafe { std::mem::transmute(INPUT.load(Ordering::Acquire)) };
    unsafe { accept(truck, name.as_ptr(), truck, truck, VOID, 0) };
}

// Left to itself the vehicle stops thinking, with the brake still pushing it the
// way it last did, and nothing plays the way in and out. The think of
// CPropVehicleViewController, which is built on it, does both. The engine is for
// each kind of vehicle to start, once its driver sits.
unsafe extern "thiscall" fn think(this: Ptr) {
    let under_way = |which: usize| unsafe { *this.byte_add(which).cast::<bool>() };
    let (comes, goes) = (under_way(GETTING_IN), under_way(GETTING_OUT));
    let whole = player::server().map_or_else(
        || SHORT_THINK.load(Ordering::Acquire),
        |base| base + FULL_THINK,
    );
    let whole: Think = unsafe { std::mem::transmute(whole) };
    unsafe { whole(this) };
    if comes && !under_way(GETTING_IN) {
        unsafe { tell(this, c"TurnOn") };
        unsafe { tell(this, c"HandBrakeOff") };
    }
    if goes && !under_way(GETTING_OUT) {
        unsafe { tell(this, c"HandBrakeOn") };
        unsafe { tell(this, c"TurnOff") };
    }
}

unsafe extern "thiscall" fn input(
    this: Ptr,
    name: Text,
    activator: Ptr,
    caller: Ptr,
    value: Variant,
    output: i32,
) -> bool {
    if !name.is_null() && unsafe { player::slot_of_entity(activator) } != 0 {
        let name = unsafe { CStr::from_ptr(name) }.to_bytes();
        let sits = unsafe { *activator.byte_add(IN_VEHICLE).cast::<u32>() };
        let sits = unsafe { player::from_handle(sits) };
        // The use key finds the truck itself, whatever is in front of it.
        let used = name.eq_ignore_ascii_case(b"Use");
        if used && sits == Some(this) {
            unsafe { leave(this, activator) };
            return true;
        }
        let door = used && unsafe { at_door(this, activator) };
        if sits.is_none() && (door || name.eq_ignore_ascii_case(b"EnterVehicle")) {
            unsafe { seat(this, activator) };
            return true;
        }
    }
    let original: Input = unsafe { std::mem::transmute(INPUT.load(Ordering::Acquire)) };
    unsafe { original(this, name, activator, caller, value, output) }
}

// None for one whose script could not be read.
unsafe fn vehicle(truck: Ptr) -> Option<Ptr> {
    type Vehicle = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    let get: Vehicle = unsafe { std::mem::transmute(method(truck, SERVER_VEHICLE)) };
    let vehicle = unsafe { get(truck) };
    (!vehicle.is_null()).then_some(vehicle)
}

unsafe fn seat(truck: Ptr, driver: Ptr) {
    type Enter = unsafe extern "thiscall" fn(Ptr, Ptr, bool);
    if unsafe { player::alive(driver) }
        && let Some(vehicle) = unsafe { vehicle(truck) }
    {
        let enter: Enter = unsafe { std::mem::transmute(method(vehicle, PASSENGER_ENTRY)) };
        unsafe { enter(vehicle, driver, true) };
        log("truck: a driver gets in");
    }
}

// Only once it stands still, and nobody is on the way in or out already.
unsafe fn leave(truck: Ptr, driver: Ptr) {
    type May = unsafe extern "thiscall" fn(Ptr, Ptr) -> bool;
    type Exit = unsafe extern "thiscall" fn(Ptr, Ptr) -> bool;
    let drivable = unsafe { truck.byte_add(DRIVABLE) };
    let may: May = unsafe { std::mem::transmute(method(drivable, CAN_EXIT)) };
    if unsafe { may(drivable, driver) }
        && let Some(vehicle) = unsafe { vehicle(truck) }
    {
        let exit: Exit = unsafe { std::mem::transmute(method(vehicle, PASSENGER_EXIT)) };
        unsafe { exit(vehicle, driver) };
        log("truck: a driver gets out");
    }
}

unsafe fn at_door(truck: Ptr, player: Ptr) -> bool {
    let (eyes, angles) = unsafe { player::eyes(player) };
    let [pitch, yaw, _] = angles.map(f32::to_radians);
    let ahead = [
        pitch.cos() * yaw.cos(),
        pitch.cos() * yaw.sin(),
        -pitch.sin(),
    ];
    let ahead = std::array::from_fn(|i| eyes[i] + ahead[i]);
    unsafe {
        meets_door(
            player::seen_from(truck, eyes),
            player::seen_from(truck, ahead),
        )
    }
}

// Whether a look from one place through another falls on the driver's door, both
// as the truck has them: along its second axis, with its left on the way down
// the first.
fn meets_door(eyes: Vector, ahead: Vector) -> bool {
    let step: Vector = std::array::from_fn(|i| ahead[i] - eyes[i]);
    let far = (DOOR - eyes[0]) / step[0];
    let at = |i: usize| eyes[i] + step[i] * far;
    eyes[0] < DOOR
        && (0.0..REACH).contains(&far)
        && (DOOR_LENGTH.0..DOOR_LENGTH.1).contains(&at(1))
        && (DOOR_HEIGHT.0..DOOR_HEIGHT.1).contains(&at(2))
}

// Straight behind is where left meets right, so someone who turns past the end
// stays at the end they came from.
fn turned(yaw: f32, last: f32) -> f32 {
    let yaw = (yaw + 180.0).rem_euclid(360.0) - 180.0;
    if yaw > LEFT && last < 0.0 {
        RIGHT
    } else {
        yaw.clamp(RIGHT, LEFT)
    }
}

unsafe extern "thiscall" fn view_angles(this: Ptr, driver: Ptr, cmd: Ptr) {
    let original: View = unsafe { std::mem::transmute(VIEW.load(Ordering::Acquire)) };
    unsafe { original(this, driver, cmd) };
    let yaw = unsafe { &mut *cmd.byte_add(YAW).cast::<f32>() };
    if on_the_way_in(Instant::now()) {
        // Someone who gets in ends up looking ahead, not where they last looked.
        LOOKED.store(0f32.to_bits(), Ordering::Relaxed);
        *yaw = AHEAD;
        unsafe { *cmd.byte_add(YAW - 4).cast::<f32>() = 0.0 };
        return;
    }
    let now = turned(*yaw - AHEAD, f32::from_bits(LOOKED.load(Ordering::Relaxed)));
    LOOKED.store(now.to_bits(), Ordering::Relaxed);
    *yaw = now + AHEAD;
}

fn on_the_way_in(now: Instant) -> bool {
    let Ok(mut ride) = RIDE.lock() else {
        return false;
    };
    let began = ride
        .filter(|(_, last)| now.duration_since(*last) < AWAY)
        .map_or(now, |(began, _)| began);
    *ride = Some((began, now));
    now.duration_since(began) < WAY_IN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_looks_behind_over_the_right_shoulder_only() {
        assert_eq!(turned(30.0, 0.0), 30.0);
        assert_eq!(turned(120.0, 80.0), LEFT);
        assert_eq!(turned(-150.0, -140.0), -150.0);
        assert_eq!(turned(210.0, -140.0), -150.0);
        assert_eq!(turned(-176.0, -168.0), RIGHT);
        // Too quick for the end to be seen on the way.
        assert_eq!(turned(-200.0, -165.0), RIGHT);
        assert_eq!(turned(170.0, 85.0), LEFT);
    }

    #[test]
    fn only_the_drivers_door_lets_you_in() {
        let look = |eyes: Vector, step: Vector| {
            meets_door(eyes, std::array::from_fn(|i| eyes[i] + step[i]))
        };
        assert!(look([-96.0, 22.0, 64.0], [0.98, 0.0, -0.2]));
        // The door behind it, too far off, turned away, and from the other side.
        assert!(!look([-96.0, -30.0, 64.0], [0.98, 0.0, -0.2]));
        assert!(!look([-200.0, 22.0, 64.0], [1.0, 0.0, 0.0]));
        assert!(!look([-96.0, 22.0, 64.0], [-1.0, 0.0, 0.0]));
        assert!(!look([96.0, 22.0, 64.0], [-1.0, 0.0, 0.0]));
    }
}
