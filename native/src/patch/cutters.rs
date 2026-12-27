use super::{Edit, aboard, button};
use crate::patch::player;
use crate::{Ptr, Text, console::log, session};
use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};

// The campaign has no bolt cutter item. Picking them up unlocks a button on the
// chain for everyone. Remember who took them and keep it locked for the others.
struct Cutters {
    map: &'static CStr,
    // Saved with the game, so the owner survives a reload.
    global: &'static CStr,
    pickup: Button,
    chain: &'static CStr,
}

enum Button {
    Name(&'static CStr),
    Model(&'static CStr),
}

const CUTTERS: &[Cutters] = &[
    Cutters {
        map: c"infra_c2_m1_reserve1",
        global: c"infra_mp_cutters_reserve1",
        pickup: Button::Name(c"tool"),
        chain: c"plant_exit_door_cut",
    },
    Cutters {
        map: c"infra_c4_m2_furnace",
        global: c"infra_mp_cutters_furnace",
        pickup: Button::Name(c"take_bcutter"),
        chain: c"plant_exit_door_cut",
    },
    Cutters {
        map: c"infra_c5_m2b_sewer2",
        global: c"infra_mp_cutters_sewer2",
        pickup: Button::Model(c"*77"),
        chain: c"gate_chain_button",
    },
    Cutters {
        map: c"infra_c8_m4_isle2",
        global: c"infra_mp_cutters_isle2",
        pickup: Button::Model(c"*73"),
        chain: c"moonshiner_door_cut",
    },
];

// server.dll 6905. infra_button is a door, func_button is not.
const INFRA_USE: usize = 0x0028_D060;
const BASE_USE: usize = 0x000B_6500;
const DOOR_LOCKED: usize = 0x410;
const USE_TOGGLE: i32 = 3;
const USE_SLOT: usize = 0x194;
const BUTTON_LOCKED: usize = 0x414;
const FIRE_OUTPUT: usize = 0x000E_9B50;
const FIRST_OUTPUT: usize = 0x510;
const SECOND_OUTPUT: usize = 0x540;
const GLOBAL_INDEX: usize = 0x0015_8530;
const GLOBAL_ADD: usize = 0x0015_8A10;
const GLOBAL_SET: usize = 0x0015_8420;
const GLOBAL_GET: usize = 0x0015_85C0;

static INFRA_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static BASE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

static FIRST_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SECOND_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Fire = unsafe extern "thiscall" fn(Ptr, Ptr, Ptr, f32);
type Use = unsafe extern "thiscall" fn(Ptr, Ptr, Ptr, i32, f32);

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x005B_65E8,
        INFRA_USE,
        || use_infra as *const () as usize,
        &INFRA_ORIGINAL,
    ),
    Edit::hook(
        0x0052_1970,
        BASE_USE,
        || use_base as *const () as usize,
        &BASE_ORIGINAL,
    ),
    Edit::call(
        0x0028_D0B9,
        FIRE_OUTPUT,
        || fire_first as *const () as usize,
        &FIRST_ORIGINAL,
    ),
    Edit::call(
        0x0028_D0CF,
        FIRE_OUTPUT,
        || fire_second as *const () as usize,
        &SECOND_ORIGINAL,
    ),
];

fn source(output: Ptr, offset: usize, caller: Ptr, coop: bool) -> Ptr {
    if coop {
        output.wrapping_byte_sub(offset)
    } else {
        caller
    }
}

unsafe extern "thiscall" fn fire_first(output: Ptr, user: Ptr, caller: Ptr, delay: f32) {
    let original: Fire = unsafe { std::mem::transmute(FIRST_ORIGINAL.load(Ordering::Acquire)) };
    let from = source(output, FIRST_OUTPUT, caller, session::coop_active());
    unsafe { original(output, user, from, delay) };
}

unsafe extern "thiscall" fn fire_second(output: Ptr, user: Ptr, caller: Ptr, delay: f32) {
    let original: Fire = unsafe { std::mem::transmute(SECOND_ORIGINAL.load(Ordering::Acquire)) };
    let from = source(output, SECOND_OUTPUT, caller, session::coop_active());
    unsafe { original(output, user, from, delay) };
}

fn same(a: &CStr, b: &CStr) -> bool {
    a.to_bytes().eq_ignore_ascii_case(b.to_bytes())
}

unsafe fn global_index(base: usize, name: &CStr) -> i32 {
    type Index = unsafe extern "C" fn(Text) -> i32;
    let index: Index = unsafe { std::mem::transmute(base + GLOBAL_INDEX) };
    unsafe { index(name.as_ptr()) }
}

unsafe fn owner(name: &CStr) -> usize {
    type Get = unsafe extern "C" fn(i32) -> i32;
    let Some(base) = player::server() else {
        return 0;
    };
    let index = unsafe { global_index(base, name) };
    if index < 0 {
        return 0;
    }
    let get: Get = unsafe { std::mem::transmute(base + GLOBAL_GET) };
    usize::try_from(unsafe { get(index) }).unwrap_or(0)
}

unsafe fn set_owner(name: &CStr, slot: usize) {
    type Add = unsafe extern "C" fn(Text, Text, i32) -> i32;
    type Set = unsafe extern "C" fn(i32, i32);
    let Some(base) = player::server() else { return };
    unsafe {
        if global_index(base, name) < 0 {
            let add: Add = std::mem::transmute(base + GLOBAL_ADD);
            add(name.as_ptr(), player::map().as_ptr(), 1);
        }
        let set: Set = std::mem::transmute(base + GLOBAL_SET);
        set(global_index(base, name), slot as i32);
    }
}

// The chain stays shut only while its owner is there to open it.
fn denied(owner: usize, user: usize, owner_present: bool) -> bool {
    player::slots().contains(&owner)
        && player::slots().contains(&user)
        && owner != user
        && owner_present
}

unsafe fn pressed(button: Ptr, user: Ptr, lock: Option<usize>, press: impl FnOnce()) {
    let map = unsafe { player::map() };
    let Some(cutters) = CUTTERS.iter().find(|c| same(c.map, map)) else {
        return press();
    };
    let slot = unsafe { player::slot_of_entity(user) };
    let name = unsafe { player::name(button) };

    if let Some(lock) = lock
        && same(name, cutters.chain)
    {
        let owner = unsafe { owner(cutters.global) };
        let present = unsafe { player::connected(owner) }.is_some();
        if denied(owner, slot, present) {
            // Let the stock code play the locked sound and its "need cutters" line.
            let locked = unsafe { button.byte_add(lock).cast::<u8>() };
            let before = unsafe { locked.replace(1) };
            press();
            unsafe { locked.write(before) };
            log("cutters: another player has them");
            return;
        }
    }

    let pickup = match cutters.pickup {
        Button::Name(wanted) => same(name, wanted),
        Button::Model(wanted) => same(unsafe { player::model(button) }, wanted),
    };
    press();
    if pickup && slot != 0 {
        unsafe { set_owner(cutters.global, slot) };
        log(&format!("cutters: player {slot} took them"));
    }
}

unsafe extern "thiscall" fn use_infra(this: Ptr, user: Ptr, caller: Ptr, kind: i32, value: f32) {
    let original: Use = unsafe { std::mem::transmute(INFRA_ORIGINAL.load(Ordering::Acquire)) };
    unsafe {
        button::pressed(this, user, || {
            pressed(this, user, Some(DOOR_LOCKED), || {
                aboard::pressed(this, user, DOOR_LOCKED, || {
                    original(this, user, caller, kind, value)
                });
            });
        });
    }
}

pub(super) unsafe fn is_button(entity: Ptr) -> bool {
    unsafe {
        *(*entity.cast::<*const usize>()).byte_add(USE_SLOT) == use_infra as *const () as usize
    }
}

pub(super) unsafe fn press(button: Ptr, user: Ptr) {
    let original: Use = unsafe { std::mem::transmute(INFRA_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(button, user, user, USE_TOGGLE, 0.0) };
}

unsafe extern "thiscall" fn use_base(this: Ptr, user: Ptr, caller: Ptr, kind: i32, value: f32) {
    let original: Use = unsafe { std::mem::transmute(BASE_ORIGINAL.load(Ordering::Acquire)) };
    unsafe {
        pressed(this, user, None, || {
            aboard::pressed(this, user, BUTTON_LOCKED, || {
                original(this, user, caller, kind, value)
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOST: usize = 1;
    const GUEST: usize = 4;

    #[test]
    fn a_button_that_removes_itself_spares_the_player() {
        let button = 0x1000 as Ptr;
        let user = 0x9000 as Ptr;
        for offset in [FIRST_OUTPUT, SECOND_OUTPUT] {
            let output = button.wrapping_byte_add(offset);
            assert_eq!(source(output, offset, user, true), button);
            assert_eq!(source(output, offset, user, false), user);
        }
    }

    #[test]
    fn only_the_owner_cuts_while_present() {
        assert!(!denied(HOST, HOST, true));
        assert!(denied(HOST, GUEST, true));
        assert!(denied(GUEST, HOST, true));
        assert!(!denied(GUEST, HOST, false));
        assert!(!denied(0, GUEST, false));
    }
}
