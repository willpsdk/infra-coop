use super::{Edit, passenger};
use crate::Ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

const SIMULATE: usize = 0x001B_3BE0;
const EFFECT: usize = 0x2490;
const EF_DIMLIGHT: u8 = 4;
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Simulate = unsafe extern "thiscall" fn(Ptr) -> bool;
type Toggle = unsafe extern "thiscall" fn(Ptr);
type EyePosition = unsafe extern "thiscall" fn(Ptr, *mut Vector) -> *mut Vector;
type EyeAngles = unsafe extern "thiscall" fn(Ptr) -> *const Vector;
type AngleQuaternion = unsafe extern "C" fn(*const Vector, *mut Quaternion);
type Project = unsafe extern "thiscall" fn(Ptr, Vector, Quaternion);

#[repr(C)]
#[derive(Default)]
struct Vector([f32; 3]);

#[repr(C)]
#[derive(Default)]
struct Quaternion([f32; 4]);

pub(super) const EDITS: &[Edit] = &[
    // The INFRA projector reads charge, boost and upgrade from the local player.
    // Recover its actual owner from the embedded effect instead (lea esi,[ecx-2490h]).
    Edit::bytes(
        0x001A_FB76,
        &[
            0x6A, 0xFF, 0xE8, 0x53, 0x22, 0xEA, 0xFF, 0x8B, 0xF0, 0x83, 0xC4, 0x04,
        ],
        &[
            0x8D, 0xB1, 0x70, 0xDB, 0xFF, 0xFF, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90,
        ],
    ),
    Edit::hook(
        0x004E_0CA4,
        SIMULATE,
        || simulate as *const () as usize,
        &ORIGINAL,
    ),
];

unsafe extern "thiscall" fn simulate(player: Ptr) -> bool {
    let addr = ORIGINAL.load(Ordering::Acquire);
    let original: Simulate = unsafe { std::mem::transmute(addr) };
    let result = unsafe { original(player) };

    // The stock path already handles first-person viewmodel attachments.
    if unsafe { *player.byte_add(0x19E8).cast::<u8>() } == 0 {
        unsafe {
            passenger::frame(player);
            update_remote(addr - SIMULATE, player);
        }
    }
    result
}

unsafe fn update_remote(base: usize, player: Ptr) {
    let effect = unsafe { player.byte_add(EFFECT) };
    let active = unsafe { *effect.cast::<u8>() != 0 };
    let alive = unsafe { *player.byte_add(0x357).cast::<u8>() == 0 };
    let enabled = unsafe { *player.byte_add(0xE8).cast::<u8>() & EF_DIMLIGHT != 0 };
    let visible = alive && enabled;

    if active != visible {
        let toggle = if visible { 0x000C_9410 } else { 0x000C_9530 };
        let switch: Toggle = unsafe { std::mem::transmute(base + toggle) };
        unsafe { switch(effect) };
    }
    if visible {
        unsafe { project(base, player, effect) };
    }
}

// From inside the head, the partner's own body shadows most of the beam. The
// hull is 16 units in radius, so this far ahead can never be through a wall.
const AHEAD: f32 = 16.0;

fn push_forward(origin: &mut Vector, angles: &Vector) {
    let (pitch, yaw) = (angles.0[0].to_radians(), angles.0[1].to_radians());
    origin.0[0] += AHEAD * pitch.cos() * yaw.cos();
    origin.0[1] += AHEAD * pitch.cos() * yaw.sin();
    // Ceilings can sit close above the eyes.
    origin.0[2] += (-AHEAD * pitch.sin()).min(6.0);
}

unsafe fn project(base: usize, player: Ptr, effect: Ptr) {
    let position: EyePosition = unsafe { std::mem::transmute(base + 0x0021_54F0) };
    let angles: EyeAngles = unsafe { std::mem::transmute(base + 0x001E_46C0) };
    let convert: AngleQuaternion = unsafe { std::mem::transmute(base + 0x002F_DB30) };
    let update: Project = unsafe { std::mem::transmute(base + 0x001A_FB60) };

    let mut origin = Vector::default();
    let mut rotation = Quaternion::default();
    unsafe {
        position(player, &mut origin);
        let mut facing = Vector((*angles(player)).0);
        if let Some((eyes, looking)) = passenger::view(player) {
            (origin, facing) = (Vector(eyes), Vector(looking));
        }
        push_forward(&mut origin, &facing);
        convert(&facing, &mut rotation);
        update(effect, origin, rotation);
    }
}
