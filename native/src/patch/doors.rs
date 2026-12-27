//! The company truck only animates its driver's door. The passenger door is a
//! bone of its own and a mirror image, so it is given the same swing on its side.
//! A map picks the doors by name: `driver_door_action_l` for the driver's,
//! `_r` for the passenger's, and `_all` or the game's own name for both.

use super::{Edit, player};
use crate::{Ptr, Text};
use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};

type Vec3 = [f32; 3];
type Quat = [f32; 4];
type Blend = unsafe extern "thiscall" fn(Ptr, Ptr, *mut Vec3, *mut Quat, f32, u32);

// client.dll 6905, C_BaseAnimating::StandardBlendingRules.
const BLEND: usize = 0x0002_CD30;

// car_007_driveable.mdl. Both doors hang straight off the model's root.
const PASSENGER: (usize, &CStr) = (1, c"Ovi2");
const DRIVER: (usize, &CStr) = (2, c"Ovi1");

// mstudiobone_t
const BONE: usize = 216;
const FLAGS: usize = 160;

// server.dll 6905, CDynamicProp::InputSetAnimation and its entry in the input table.
const SET_ANIMATION: usize = 0x001D_D9B0;
const INPUT_ENTRY: usize = 0x006C_57DC + 0x18;
// variant_t after the activator and the caller: the value, then its type.
const VALUE: usize = 8;
const KIND: usize = VALUE + 16;
const FIELD_STRING: i32 = 2;
const TRUCK: &CStr = c"models/props_vehicles/car_007_driveable.mdl";
const ACTION: &CStr = c"driver_door_action";
// m_iTeamNum, which the server sends to everyone and a prop has no use for.
const SERVER_TEAM: usize = 0x2F4;
const CLIENT_TEAM: usize = 0xEC;
const BOTH: i32 = 0;
const LEFT: i32 = 1;
const RIGHT: i32 = 2;

type SetAnimation = unsafe extern "thiscall" fn(Ptr, Ptr);

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ANIMATE: AtomicUsize = AtomicUsize::new(0);

pub(super) const SERVER_EDITS: &[Edit] = &[Edit::hook(
    INPUT_ENTRY,
    SET_ANIMATION,
    || set_animation as *const () as usize,
    &ANIMATE,
)];

// Which doors an animation name asks for.
fn side(name: &[u8]) -> Option<i32> {
    let rest = name
        .to_ascii_lowercase()
        .strip_prefix(ACTION.to_bytes())?
        .to_vec();
    match rest.as_slice() {
        b"" | b"_all" => Some(BOTH),
        b"_l" => Some(LEFT),
        b"_r" => Some(RIGHT),
        _ => None,
    }
}

unsafe extern "thiscall" fn set_animation(prop: Ptr, input: Ptr) {
    let original: SetAnimation = unsafe { std::mem::transmute(ANIMATE.load(Ordering::Acquire)) };
    let value = unsafe { input.byte_add(VALUE).cast::<Text>() };
    let asked = unsafe {
        (field::<i32>(input, KIND) == FIELD_STRING
            && !(*value).is_null()
            && player::model(prop)
                .to_bytes()
                .eq_ignore_ascii_case(TRUCK.to_bytes()))
        .then(|| side(CStr::from_ptr(*value).to_bytes()))
        .flatten()
    };
    let Some(asked) = asked else {
        return unsafe { original(prop, input) };
    };
    unsafe {
        prop.byte_add(SERVER_TEAM).cast::<i32>().write(asked);
        // The model itself only knows the plain name.
        let name = *value;
        value.write(ACTION.as_ptr().cast());
        original(prop, input);
        value.write(name);
    }
}

// Its slot in C_DynamicProp's vtable.
pub(super) const EDITS: &[Edit] = &[Edit::hook(
    0x0049_DE50,
    BLEND,
    || blend as *const () as usize,
    &ORIGINAL,
)];

fn mul([ax, ay, az, aw]: Quat, [bx, by, bz, bw]: Quat) -> Quat {
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

// Where the passenger door is, from where the driver's is. Nothing animates the
// passenger door, so what the game gives for it is how a closed door stands. In a
// pose the model is a quarter turned: left and right are along the second axis.
fn mirror([x, y, z]: Vec3, driver: Quat, closed: Quat) -> (Vec3, Quat) {
    let [cx, cy, cz, cw] = closed;
    let [sx, sy, sz, sw] = mul(driver, [-cx, -cy, -cz, cw]);
    ([x, -y, z], mul([-sx, sy, -sz, sw], closed))
}

// A closed door, from how the one across from it stands closed.
fn across([x, y, z]: Vec3, [qx, qy, qz, qw]: Quat) -> (Vec3, Quat) {
    ([x, -y, z], [-qx, qy, -qz, qw])
}

unsafe fn field<T: Copy>(object: Ptr, offset: usize) -> T {
    unsafe { object.byte_add(offset).cast::<T>().read_unaligned() }
}

// The driver's door bone, if this model is the truck.
unsafe fn door(hdr: Ptr) -> Option<Ptr> {
    let model = unsafe { field::<Ptr>(hdr, 0) };
    if model.is_null() || unsafe { field::<i32>(model, 0x9C) } <= DRIVER.0 as i32 {
        return None;
    }
    let bones = unsafe { model.byte_add(field::<u32>(model, 0xA0) as usize) };
    let named = |(index, name): (usize, &CStr)| unsafe {
        let bone = bones.byte_add(index * BONE);
        let label = bone.byte_add(field::<u32>(bone, 0) as usize);
        CStr::from_ptr(label.cast()) == name
    };
    (named(PASSENGER) && named(DRIVER)).then(|| unsafe { bones.byte_add(DRIVER.0 * BONE) })
}

unsafe extern "thiscall" fn blend(
    prop: Ptr,
    hdr: Ptr,
    pos: *mut Vec3,
    rot: *mut Quat,
    time: f32,
    mask: u32,
) {
    let original: Blend = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(prop, hdr, pos, rot, time, mask) };
    if hdr.is_null() || pos.is_null() || rot.is_null() {
        return;
    }
    let Some(door) = (unsafe { door(hdr) }) else {
        return;
    };
    // The game leaves out bones that nobody asked for.
    if unsafe { field::<u32>(door, FLAGS) } & mask == 0 {
        return;
    }
    let asked = unsafe { field::<i32>(prop, CLIENT_TEAM) };
    if asked == LEFT {
        return;
    }
    unsafe {
        let closed = *rot.add(PASSENGER.0);
        let shut = across(*pos.add(PASSENGER.0), closed);
        let (place, turned) = mirror(*pos.add(DRIVER.0), *rot.add(DRIVER.0), closed);
        *pos.add(PASSENGER.0) = place;
        *rot.add(PASSENGER.0) = turned;
        if asked == RIGHT {
            (*pos.add(DRIVER.0), *rot.add(DRIVER.0)) = shut;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A turn about the upright axis.
    fn yaw(degrees: f32) -> Quat {
        let (sin, cos) = (degrees.to_radians() * 0.5).sin_cos();
        [0.0, 0.0, sin, cos]
    }

    #[test]
    fn a_map_picks_the_doors_by_name() {
        assert_eq!(side(b"driver_door_action"), Some(BOTH));
        assert_eq!(side(b"Driver_Door_Action_All"), Some(BOTH));
        assert_eq!(side(b"driver_door_action_l"), Some(LEFT));
        assert_eq!(side(b"driver_door_action_r"), Some(RIGHT));
        assert_eq!(side(b"driver_door_action_x"), None);
        assert_eq!(side(b"startup"), None);
    }

    // The numbers of the truck: closed is a half turn, and its hinges are 75 apart.
    #[test]
    fn the_passenger_door_swings_out_the_other_way() {
        for swing in [0.0, 30.0, -55.0] {
            let driver = yaw(180.0 + swing);
            let (place, turned) = mirror([44.0, 37.6, 35.3], driver, yaw(180.0));
            assert_eq!(place, [44.0, -37.6, 35.3]);
            // Either sign of a quaternion is the same turn.
            let wanted = yaw(180.0 - swing);
            let same: f32 = turned.into_iter().zip(wanted).map(|(a, b)| a * b).sum();
            assert!(same.abs() > 0.999, "{swing}: {turned:?}");
        }
    }
}
