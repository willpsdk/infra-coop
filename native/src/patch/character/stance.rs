use super::{Memory, Ptr, Quat, Vec3, field};
use std::ffi::CStr;
use std::sync::Mutex;
use std::time::Instant;

// Seconds from standing to fully crouched.
const DURATION: f32 = 0.3;

struct Stance {
    progress: f32,
    updated: Instant,
}

static STANCE: Mutex<Memory<Stance>> = Mutex::new(Memory::new());

fn step(progress: f32, ducked: bool, seconds: f32) -> f32 {
    let change = seconds / DURATION;
    (progress + if ducked { change } else { -change }).clamp(0.0, 1.0)
}

pub(super) fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

// The duck flag flips in one tick. Returns how far the partner has crouched.
pub(super) fn ease(player: usize, ducked: bool) -> f32 {
    let now = Instant::now();
    let Ok(mut stances) = STANCE.lock() else {
        return f32::from(u8::from(ducked));
    };
    let progress = match stances.take(player) {
        Some(last) => {
            let seconds = now.duration_since(last.updated).as_secs_f32();
            step(last.progress, ducked, seconds)
        }
        // First sight of this player, there is nothing to blend from.
        None => f32::from(u8::from(ducked)),
    };
    let updated = now;
    stances.keep(player, Stance { progress, updated });
    smooth(progress)
}

// Only modify initialized bones on the INFRA Bip001 rig. Other player models
// can have a different skeleton even when they share the same activity names.
pub(super) unsafe fn supports(hdr: Ptr, mask: u32) -> bool {
    let model = unsafe { field::<Ptr>(hdr, 0) };
    if model.is_null() || unsafe { field::<i32>(model, 0x9C) } < 21 {
        return false;
    }

    let offset = unsafe { field::<u32>(model, 0xA0) } as usize;
    let bones = unsafe { model.byte_add(offset) };
    for (index, name) in [
        (0, c"Bip001_root"),
        (3, c"Bip001 L Thigh"),
        (20, c"Bip001 R Hand"),
    ] {
        let bone = unsafe { bones.byte_add(index * 216) };
        let label = unsafe { bone.byte_add(field::<u32>(bone, 0) as usize) };
        if unsafe { CStr::from_ptr(label.cast()) } != name {
            return false;
        }
    }
    // Every pose moves the root. A pass that only wants attachments leaves the
    // legs out, and writing to a bone that nobody asked for changes nothing.
    unsafe { field::<u32>(bones, 160) & mask != 0 }
}

// Post-multiply the blended local quaternion by a rotation about the joint's Z axis.
pub(super) fn bend(q: &mut Quat, degrees: f32) {
    let (s, c) = (degrees.to_radians() * 0.5).sin_cos();
    let [x, y, z, w] = *q;
    *q = [x * c + y * s, y * c - x * s, z * c + w * s, w * c - z * s];
}

// How far the hips sink so that the feet stay on the floor while the legs fold.
fn drop(amount: f32) -> f32 {
    const LEG: f32 = 17.5;
    let hip = (60.0 * amount).to_radians().cos();
    let shin = (50.0 * amount).to_radians().cos();
    LEG * (2.0 - hip - shin)
}

pub(super) fn crouch(root: &mut Vec3, joints: &mut [Quat], amount: f32) {
    root[2] -= drop(amount);
    for hip in [3, 6] {
        bend(&mut joints[hip], 60.0 * amount);
        bend(&mut joints[hip + 1], -110.0 * amount);
        bend(&mut joints[hip + 2], 50.0 * amount);
    }
    bend(&mut joints[9], 22.0 * amount);
    bend(&mut joints[11], -15.0 * amount);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crouch_blends_both_ways_without_a_jump() {
        let mut progress = 0.0;
        let mut last = 0.0;
        for _ in 0..30 {
            progress = step(progress, true, 1.0 / 60.0);
            assert!(smooth(progress) >= last && smooth(progress) - last < 0.1);
            last = smooth(progress);
        }
        assert_eq!(progress, 1.0);
        assert_eq!(step(progress, false, 10.0), 0.0);
    }

    #[test]
    fn everyone_crouches_on_their_own() {
        for _ in 0..3 {
            for player in 1..4 {
                assert_eq!(ease(player, player == 2), f32::from(u8::from(player == 2)));
            }
        }
    }

    #[test]
    fn hips_sink_to_the_crouched_height() {
        assert_eq!(drop(0.0), 0.0);
        assert!((drop(1.0) - 15.0).abs() < 0.1);
    }
}
