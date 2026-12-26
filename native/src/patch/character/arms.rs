//! Arm and finger poses for what the partner is holding. The camera and torch
//! grips were fitted to the hands of the Mark model, the phone pose comes from an
//! NPC animation, and the fingers close round the radio until they touch it. All are local rotations for the INFRA Bip001 skeleton
//! and belong with the prop offsets in `patch/held.rs`.

use super::{Memory, Ptr, Quat, field};
use crate::talk::stage::Radio as Place;
use std::ffi::CStr;
use std::sync::Mutex;
use std::time::Instant;

// Seconds to raise or lower an arm.
const DURATION: f32 = 0.35;
const FINGERS: usize = 19;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Item {
    Nothing,
    Camera,
    Phone,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Pose {
    // Upper arm, forearm and hand.
    arm: [Quat; 3],
    // Little finger to thumb, in the order of the skeleton.
    fingers: [Quat; FINGERS],
}

#[rustfmt::skip]
const TORCH: Pose = Pose {
    arm: [[-0.1472, 0.2830, -0.5209, 0.7918], [-0.3840, 0.2872, -0.5255, 0.7028], [-0.2758, 0.5308, -0.0906, 0.7962]],
    fingers: [
        [0.0068, -0.0995, 0.0720, 0.9924],
        [-0.1138, -0.0318, 0.4402, 0.8901],
        [0.0510, 0.0192, 0.1312, 0.9899],
        [0.0041, 0.0286, 0.0985, 0.9947],
        [-0.0611, -0.0538, 0.0019, 0.9967],
        [-0.0106, -0.0245, 0.5493, 0.8352],
        [0.0011, 0.0391, 0.2027, 0.9785],
        [-0.0052, -0.0193, 0.4227, 0.9060],
        [0.0332, 0.0134, 0.0554, 0.9978],
        [0.0000, -0.0000, 0.5250, 0.8511],
        [0.0000, -0.0000, 0.1558, 0.9878],
        [0.0000, -0.0000, 0.5632, 0.8263],
        [0.1126, 0.0704, 0.0243, 0.9908],
        [0.0000, -0.0000, 0.5070, 0.8620],
        [0.0000, -0.0000, 0.0874, 0.9962],
        [0.0000, -0.0000, 0.5301, 0.8479],
        [-0.7934, -0.5445, 0.1550, -0.2238],
        [-0.0494, 0.2278, 0.3051, 0.9233],
        [-0.0000, 0.0000, 0.2098, 0.9777],
    ],
};

#[rustfmt::skip]
const CAMERA: Pose = Pose {
    arm: [[0.2683, -0.4737, -0.6193, 0.5657], [0.4971, -0.2590, -0.3827, 0.7344], [0.3830, 0.0399, 0.1256, 0.9143]],
    fingers: [
        [-0.0065, 0.0948, 0.0720, 0.9929],
        [0.1112, 0.0399, 0.3753, 0.9194],
        [-0.0541, -0.0064, 0.3654, 0.9292],
        [-0.0043, -0.0285, 0.1051, 0.9940],
        [0.0610, 0.0796, 0.0035, 0.9949],
        [0.0072, 0.0257, 0.4341, 0.9005],
        [-0.0093, -0.0380, 0.4019, 0.9149],
        [0.0013, 0.0199, 0.2361, 0.9715],
        [-0.0330, -0.0182, 0.0556, 0.9977],
        [-0.0000, 0.0000, 0.3011, 0.9536],
        [-0.0000, 0.0000, 0.4324, 0.9017],
        [-0.0000, 0.0000, 0.1748, 0.9846],
        [-0.1101, -0.1561, 0.0339, 0.9810],
        [-0.0000, 0.0000, 0.2301, 0.9732],
        [-0.0000, 0.0000, 0.3149, 0.9491],
        [-0.0000, -0.0000, 0.2813, 0.9596],
        [0.7971, 0.3995, 0.1105, -0.4392],
        [0.0668, -0.2234, 0.2331, 0.9441],
        [-0.0000, -0.0000, -0.0787, 0.9969],
    ],
};

#[rustfmt::skip]
const PHONE: Pose = Pose {
    arm: [[-0.0533, -0.5005, -0.2535, 0.8261], [0.0000, 0.0000, -0.8636, 0.5042], [0.9334, 0.2172, 0.1991, 0.2050]],
    fingers: [
        [-0.0068, 0.0995, 0.0720, 0.9924],
        [0.0999, -0.0168, 0.0661, 0.9927],
        [-0.0503, 0.0209, 0.7737, 0.6312],
        [-0.0066, -0.0281, 0.1838, 0.9825],
        [0.0611, 0.0538, 0.0019, 0.9967],
        [0.0439, 0.2038, 0.2315, 0.9503],
        [-0.0251, -0.0300, 0.7647, 0.6433],
        [0.0004, 0.0200, 0.1945, 0.9807],
        [-0.0341, -0.0110, 0.1272, 0.9912],
        [0.1213, 0.2118, -0.0842, 0.9661],
        [0.0000, 0.0000, 0.6554, 0.7553],
        [0.0000, 0.0000, 0.6026, 0.7980],
        [-0.1164, -0.0639, 0.0807, 0.9879],
        [0.1323, 0.0301, 0.1060, 0.9851],
        [0.0000, 0.0000, 0.2519, 0.9678],
        [0.0000, 0.0000, 0.2564, 0.9666],
        [0.8604, 0.2974, 0.3634, -0.1978],
        [0.0559, -0.0971, 0.1684, 0.9793],
        [-0.0167, 0.1535, -0.0902, 0.9839],
    ],
};

// The radio in the right hand: before the chest, and at the mouth.
#[rustfmt::skip]
const RADIO: Pose = Pose {
    arm: [[-0.1003, -0.3471, -0.3808, 0.8512], [0.4643, -0.4857, -0.5353, 0.5118], [0.5369, -0.0927, 0.3078, 0.7800]],
    fingers: [
        [-0.0068, 0.0995, 0.0720, 0.9924],
        [0.0000, 0.0000, 0.2334, 0.9724],
        [0.0000, 0.0000, 0.4462, 0.8949],
        [0.0000, 0.0000, 0.4462, 0.8949],
        [0.0611, 0.0538, 0.0019, 0.9967],
        [0.0000, 0.0000, 0.5225, 0.8526],
        [0.0000, 0.0000, 0.5075, 0.8616],
        [0.0000, 0.0000, 0.5075, 0.8616],
        [-0.0332, -0.0134, 0.0554, 0.9978],
        [0.0000, 0.0000, 0.4772, 0.8788],
        [0.0000, 0.0000, 0.4772, 0.8788],
        [0.0000, 0.0000, 0.5736, 0.8192],
        [-0.1126, -0.0704, 0.0243, 0.9908],
        [0.0000, 0.0000, 0.3256, 0.9455],
        [0.0000, 0.0000, 0.5000, 0.8660],
        [0.0000, 0.0000, 0.4924, 0.8704],
        [-0.5816, -0.5155, -0.4292, 0.4601],
        [-0.0144, -0.3988, 0.4408, 0.8040],
        [-0.0000, -0.0000, 0.1661, 0.9861],
    ],
};

#[rustfmt::skip]
const TALK: Pose = Pose {
    arm: [[0.0605, -0.2686, -0.5952, 0.7549], [0.4035, -0.5770, -0.5819, 0.4069], [0.5943, 0.0486, 0.0705, 0.7997]],
    fingers: [
        [-0.0068, 0.0995, 0.0720, 0.9924],
        [0.0000, 0.0000, 0.2334, 0.9724],
        [0.0000, 0.0000, 0.4462, 0.8949],
        [0.0000, 0.0000, 0.4462, 0.8949],
        [0.0611, 0.0538, 0.0019, 0.9967],
        [0.0000, 0.0000, 0.5225, 0.8526],
        [0.0000, 0.0000, 0.5075, 0.8616],
        [0.0000, 0.0000, 0.5075, 0.8616],
        [-0.0332, -0.0134, 0.0554, 0.9978],
        [0.0000, 0.0000, 0.4772, 0.8788],
        [0.0000, 0.0000, 0.4772, 0.8788],
        [0.0000, 0.0000, 0.5736, 0.8192],
        [-0.1126, -0.0704, 0.0243, 0.9908],
        [0.0000, 0.0000, 0.3256, 0.9455],
        [0.0000, 0.0000, 0.5000, 0.8660],
        [0.0000, 0.0000, 0.4924, 0.8704],
        [-0.5816, -0.5155, -0.4292, 0.4601],
        [-0.0144, -0.3988, 0.4408, 0.8040],
        [-0.0000, -0.0000, 0.1661, 0.9861],
    ],
};

impl Pose {
    // For the other hand.
    fn mirrored(&self) -> Pose {
        let turn = |[x, y, z, w]: Quat| [-x, -y, z, w];
        Pose {
            arm: self.arm.map(turn),
            fingers: self.fingers.map(turn),
        }
    }
}

struct Side {
    joints: usize,
    fingers: usize,
}

const LEFT: Side = Side {
    joints: 14,
    fingers: 21,
};
const RIGHT: Side = Side {
    joints: 18,
    fingers: 40,
};

fn targets(torch: bool, item: Item, (place, talks): (Place, bool)) -> [Option<Pose>; 2] {
    let radio = if talks { TALK } else { RADIO };
    let right = match item {
        Item::Camera => Some(CAMERA),
        Item::Phone => Some(PHONE),
        Item::Nothing => (place == Place::Right).then_some(radio),
    };
    let left = (place == Place::Left).then(|| radio.mirrored());
    [torch.then_some(TORCH).or(left), right]
}

fn nlerp(from: Quat, to: Quat, t: f32) -> Quat {
    let dot: f32 = from.iter().zip(to).map(|(a, b)| a * b).sum();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    let mixed: Quat = std::array::from_fn(|i| from[i] * (1.0 - t) + to[i] * sign * t);
    let length = mixed.iter().map(|v| v * v).sum::<f32>().sqrt();
    mixed.map(|v| v / length)
}

impl Pose {
    fn toward(&self, to: &Pose, t: f32) -> Pose {
        Pose {
            arm: std::array::from_fn(|i| nlerp(self.arm[i], to.arm[i], t)),
            fingers: std::array::from_fn(|i| nlerp(self.fingers[i], to.fingers[i], t)),
        }
    }
}

#[derive(Clone, Copy)]
struct Arm {
    raised: f32,
    pose: Pose,
}

impl Arm {
    const DOWN: Arm = Arm {
        raised: 0.0,
        pose: TORCH,
    };

    // Raises toward a target, or lowers from the last pose held.
    fn advance(&mut self, target: Option<Pose>, seconds: f32) {
        let step = seconds / DURATION;
        let Some(target) = target else {
            self.raised = (self.raised - step).max(0.0);
            return;
        };
        self.pose = if self.raised == 0.0 {
            target
        } else {
            // Changing items with the arm up slides from one pose to the next.
            self.pose.toward(&target, (step * 2.0).min(1.0))
        };
        self.raised = (self.raised + step).min(1.0);
    }
}

struct Arms {
    arms: [Arm; 2],
    updated: Instant,
}

static ARMS: Mutex<Memory<Arms>> = Mutex::new(Memory::new());

unsafe fn named(bones: Ptr, index: usize, name: &CStr) -> bool {
    let bone = unsafe { bones.byte_add(index * 216) };
    let label = unsafe { bone.byte_add(field::<u32>(bone, 0) as usize) };
    unsafe { CStr::from_ptr(label.cast()) == name }
}

// Whether the model has the finger bones the grips were made for.
unsafe fn has_fingers(hdr: Ptr) -> bool {
    let model = unsafe { field::<Ptr>(hdr, 0) };
    if unsafe { field::<i32>(model, 0x9C) } < (RIGHT.fingers + FINGERS) as i32 {
        return false;
    }
    let bones = unsafe { model.byte_add(field::<u32>(model, 0xA0) as usize) };
    unsafe {
        named(bones, LEFT.fingers, c"Bip001 L Finger4")
            && named(bones, RIGHT.fingers, c"Bip001 R Finger4")
            && named(bones, RIGHT.fingers + FINGERS - 1, c"Bip001 R Finger02")
    }
}

// Closes the fingers round whatever the hand holds.
unsafe fn grip(hdr: Ptr, mask: u32, rot: *mut Quat, first: usize, pose: &[Quat; FINGERS], t: f32) {
    let model = unsafe { field::<Ptr>(hdr, 0) };
    let bones = unsafe { model.byte_add(field::<u32>(model, 0xA0) as usize) };
    for (index, wanted) in (first..).zip(pose) {
        // The other fingers have not been set up in this pass.
        if unsafe { field::<u32>(bones, index * 216 + 160) } & mask != 0 {
            let joint = unsafe { &mut *rot.add(index) };
            *joint = nlerp(*joint, *wanted, t);
        }
    }
}

// The caller has checked that the model has the rig these poses are for.
pub(super) unsafe fn apply(
    player: usize,
    torch: bool,
    item: Item,
    radio: (Place, bool),
    hdr: Ptr,
    mask: u32,
    rot: *mut Quat,
) {
    let now = Instant::now();
    let Ok(mut known) = ARMS.lock() else { return };
    let (mut arms, seconds) = match known.take(player) {
        Some(last) => (
            last.arms,
            now.duration_since(last.updated).as_secs_f32().min(0.1),
        ),
        None => ([Arm::DOWN; 2], 0.0),
    };
    let fingers = unsafe { has_fingers(hdr) };
    for ((arm, target), side) in arms
        .iter_mut()
        .zip(targets(torch, item, radio))
        .zip([LEFT, RIGHT])
    {
        arm.advance(target, seconds);
        if arm.raised == 0.0 {
            continue;
        }
        let amount = super::stance::smooth(arm.raised);
        for (i, wanted) in arm.pose.arm.into_iter().enumerate() {
            let joint = unsafe { &mut *rot.add(side.joints + i) };
            *joint = nlerp(*joint, wanted, amount);
        }
        if fingers {
            unsafe { grip(hdr, mask, rot, side.fingers, &arm.pose.fingers, amount) };
        }
    }
    let updated = now;
    known.keep(player, Arms { arms, updated });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_takes_the_right_hands() {
        let away = (Place::Pocket, false);
        assert_eq!(targets(false, Item::Nothing, away), [None, None]);
        assert_eq!(targets(true, Item::Nothing, away), [Some(TORCH), None]);
        assert_eq!(targets(false, Item::Camera, away), [None, Some(CAMERA)]);
        assert_eq!(targets(true, Item::Phone, away), [Some(TORCH), Some(PHONE)]);
        let right = |talks| targets(true, Item::Nothing, (Place::Right, talks));
        assert_eq!(right(false), [Some(TORCH), Some(RADIO)]);
        assert_eq!(right(true), [Some(TORCH), Some(TALK)]);
        let left = targets(false, Item::Camera, (Place::Left, false));
        assert_eq!(left, [Some(RADIO.mirrored()), Some(CAMERA)]);
    }

    #[test]
    fn an_arm_rises_and_falls_gradually() {
        let mut arm = Arm::DOWN;
        arm.advance(Some(PHONE), 0.1);
        assert!(arm.raised > 0.2 && arm.raised < 0.4);
        arm.advance(Some(PHONE), 1.0);
        assert_eq!(arm.raised, 1.0);
        arm.advance(None, 0.1);
        let held = arm.pose.arm.iter().chain(&arm.pose.fingers).flatten();
        let off = held.zip(PHONE.arm.iter().chain(&PHONE.fingers).flatten());
        // Normalising a pose moves it by rounding error only.
        assert!(arm.raised < 1.0 && off.clone().all(|(a, b)| (a - b).abs() < 0.001));
        arm.advance(None, 1.0);
        assert_eq!(arm.raised, 0.0);
    }
}
