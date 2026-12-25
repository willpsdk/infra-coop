//! The company truck only animates its driver's door. The passenger door is a
//! bone of its own and a mirror image, so it is given the same swing on its side.

use super::Edit;
use crate::Ptr;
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

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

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
    unsafe {
        let closed = *rot.add(PASSENGER.0);
        let (place, turned) = mirror(*pos.add(DRIVER.0), *rot.add(DRIVER.0), closed);
        *pos.add(PASSENGER.0) = place;
        *rot.add(PASSENGER.0) = turned;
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
