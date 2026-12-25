use super::Edit;
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

type Ptr = *mut c_void;
type ComputePose = unsafe extern "thiscall" fn(Ptr, Ptr);
type LookupPose = unsafe extern "thiscall" fn(Ptr, Ptr, *const c_char) -> i32;
type SetPose = unsafe extern "thiscall" fn(Ptr, Ptr, i32, f32) -> f32;

const MOVE_YAW: usize = 0x001F_9D90;
const AIM_PITCH: usize = 0x001F_9A40;
const LOOKUP_POSE: usize = 0x0002_15E0;
const SET_POSE: usize = 0x0001_F390;

static ORIG_MOVE: AtomicUsize = AtomicUsize::new(0);
static ORIG_PITCH: AtomicUsize = AtomicUsize::new(0);

// CPortalPlayerAnimState slots 22 and 23, client.dll build 6905.
pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x0050_0674,
        MOVE_YAW,
        || move_yaw as *const () as usize,
        &ORIG_MOVE,
    ),
    Edit::hook(
        0x0050_0678,
        AIM_PITCH,
        || aim_pitch as *const () as usize,
        &ORIG_PITCH,
    ),
];

// Only read the fields needed by the hooks. The engine owns the animation state.
#[repr(C)]
struct AnimState {
    _prefix: [u8; 0x1C],
    player: Ptr,
    _pad20: [u8; 0x1C],
    move_x: i32,
    move_y: i32,
    _body_yaw: i32,
    body_pitch: i32,
    _pad4c: [u8; 4],
    estimated_yaw: f32,
    _pad54: [u8; 0x24],
    eye_yaw: f32,
    eye_pitch: f32,
}

fn normalize_angle(deg: f32) -> f32 {
    let angle = deg % 360.0;
    if angle > 180.0 {
        angle - 360.0
    } else if angle < -180.0 {
        angle + 360.0
    } else {
        angle
    }
}

unsafe fn set_pose(base: usize, player: Ptr, hdr: Ptr, name: &CStr, value: f32) {
    if player.is_null() || hdr.is_null() || !value.is_finite() {
        return;
    }

    let lookup: LookupPose = unsafe { std::mem::transmute(base + LOOKUP_POSE) };
    let index = unsafe { lookup(player, hdr, name.as_ptr()) };
    if index >= 0 {
        let set: SetPose = unsafe { std::mem::transmute(base + SET_POSE) };
        unsafe { set(player, hdr, index, value) };
    }
}

unsafe extern "thiscall" fn move_yaw(this: Ptr, hdr: Ptr) {
    let addr = ORIG_MOVE.load(Ordering::Acquire);
    if addr == 0 {
        return;
    }

    // The original updates estimated_yaw even when both blend axes are absent.
    let original: ComputePose = unsafe { std::mem::transmute(addr) };
    unsafe { original(this, hdr) };

    let state = this.cast::<AnimState>();
    if unsafe { (*state).move_x < 0 && (*state).move_y < 0 } {
        let yaw = unsafe { (*state).estimated_yaw - (*state).eye_yaw };
        unsafe {
            set_pose(
                addr - MOVE_YAW,
                (*state).player,
                hdr,
                c"move_yaw",
                normalize_angle(yaw),
            )
        };
    }
}

unsafe extern "thiscall" fn aim_pitch(this: Ptr, hdr: Ptr) {
    let addr = ORIG_PITCH.load(Ordering::Acquire);
    if addr == 0 {
        return;
    }

    let original: ComputePose = unsafe { std::mem::transmute(addr) };
    unsafe { original(this, hdr) };

    // INFRA head_pitch takes eye pitch directly. Keep the stock body_pitch sign.
    let state = this.cast::<AnimState>();
    if unsafe { (*state).body_pitch < 0 } {
        let pitch = unsafe { (*state).eye_pitch };
        unsafe { set_pose(addr - AIM_PITCH, (*state).player, hdr, c"head_pitch", pitch) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angle_normalization_wraps_into_signed_half_turn() {
        assert_eq!(normalize_angle(0.0), 0.0);
        assert_eq!(normalize_angle(270.0), -90.0);
        assert_eq!(normalize_angle(-270.0), 90.0);
        assert_eq!(normalize_angle(540.0), 180.0);
    }
}
