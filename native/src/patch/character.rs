use super::player::{self, PLAYERS};
use super::{Edit, entities, outfit, talk};
use crate::Ptr;
use crate::talk::stage::Radio as Place;
use std::sync::atomic::{AtomicUsize, Ordering};

mod arms;
mod rig;
mod stance;

type Vec3 = [f32; 3];
type Quat = [f32; 4];
type Blend = unsafe extern "thiscall" fn(Ptr, Ptr, *mut Vec3, *mut Quat, f32, u32);

const BLEND: usize = 0x0003_FC20;

const FLAGS: usize = 0xF8;

const LOCAL: usize = 0x19E8;
const EFFECTS: usize = 0xE8;
const LIFE: usize = 0x357;
const EF_DIMLIGHT: u8 = 4;

// C_BaseCombatCharacter::GetActiveWeapon and the weapons' vtables.
const ACTIVE_WEAPON: usize = 0x0000_6B80;
const CAMERA_VTABLE: usize = 0x004D_AFB4;
const PHONE_VTABLE: usize = 0x004D_FB1C;

const ON_GROUND: u8 = 1;
const DUCKING: u8 = 2;

static ORIG_BLEND: AtomicUsize = AtomicUsize::new(0);

// C_INFRA_Player::StandardBlendingRules.
pub(super) const EDITS: &[Edit] = &[Edit::hook(
    0x004E_0E28,
    BLEND,
    || blend as *const () as usize,
    &ORIG_BLEND,
)];

// What is remembered about each of the other players, by their address. When there
// are too many, whoever has not been drawn for longest is forgotten.
struct Memory<T>(Vec<(usize, T)>);

impl<T> Memory<T> {
    const fn new() -> Self {
        Self(Vec::new())
    }

    fn take(&mut self, player: usize) -> Option<T> {
        let at = self.0.iter().position(|(known, _)| *known == player)?;
        Some(self.0.remove(at).1)
    }

    fn keep(&mut self, player: usize, value: T) {
        if self.0.len() >= PLAYERS {
            self.0.remove(0);
        }
        self.0.push((player, value));
    }
}

unsafe fn field<T: Copy>(object: Ptr, offset: usize) -> T {
    unsafe { object.byte_add(offset).cast::<T>().read_unaligned() }
}

// What another player has out: whether the flashlight is on, and the weapon.
unsafe fn holding(base: usize, player: Ptr) -> (bool, arms::Item) {
    if unsafe { field::<u8>(player, LIFE) } != 0 {
        return (false, arms::Item::Nothing);
    }
    type Active = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    let active: Active = unsafe { std::mem::transmute(base + ACTIVE_WEAPON) };
    let weapon = unsafe { active(player) };
    let item = if weapon.is_null() {
        arms::Item::Nothing
    } else {
        match unsafe { field::<usize>(weapon, 0) }.wrapping_sub(base) {
            CAMERA_VTABLE => arms::Item::Camera,
            PHONE_VTABLE => arms::Item::Phone,
            _ => arms::Item::Nothing,
        }
    };
    let torch = unsafe { field::<u8>(player, EFFECTS) } & EF_DIMLIGHT != 0;
    (torch, item)
}

unsafe extern "thiscall" fn blend(
    player: Ptr,
    hdr: Ptr,
    pos: *mut Vec3,
    rot: *mut Quat,
    time: f32,
    mask: u32,
) {
    let addr = ORIG_BLEND.load(Ordering::Acquire);
    let original: Blend = unsafe { std::mem::transmute(addr) };
    unsafe { original(player, hdr, pos, rot, time, mask) };

    if hdr.is_null() || pos.is_null() || rot.is_null() || unsafe { field::<u8>(player, LOCAL) } != 0
    {
        return;
    }
    let Some(rig) = (unsafe { rig::of(hdr) }) else {
        return;
    };
    let joints = outfit::Joints {
        model: rig.model,
        hands: [rig.order[16], rig.order[20]],
        head: rig.order[12],
    };
    unsafe { outfit::drawn(player, joints) };
    if !unsafe { rig.wanted(0, mask) } {
        return;
    }
    let flags = unsafe { field::<u8>(player, FLAGS) };
    let ducked = flags & (ON_GROUND | DUCKING) == (ON_GROUND | DUCKING);
    let amount = stance::ease(player as usize, ducked);
    let mut joints = rig.order.map(|bone| unsafe { *rot.add(bone) });
    if amount > 0.0 {
        stance::crouch(unsafe { &mut *pos.add(rig.order[0]) }, &mut joints, amount);
    }
    let base = addr - BLEND;
    let (torch, item) = unsafe { holding(base, player) };
    let radio = player::slots()
        .find(|&slot| unsafe { entities::in_slot(base, slot) } == Some(player))
        .map_or((Place::None, false), talk::radio);
    let wanted = |joint| unsafe { rig.wanted(joint, mask) };
    let shoulders = if rig.woman { arms::WOMAN } else { arms::MAN };
    let holds = arms::targets(torch, item, radio);
    arms::apply(player as usize, holds, shoulders, wanted, &mut joints);
    for (bone, joint) in rig.order.into_iter().zip(joints) {
        unsafe { *rot.add(bone) = joint };
    }
}
