use super::{CLIENT_COUNT, Edit, RESTORED};
use crate::{Ptr, console::log};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const VIEW_RVA: usize = 0x0013_1FC0;
const UPDATE_RVA: usize = 0x0013_2190;
const INDEX_OF_EDICT: usize = 0x001C_4C40;

static VIEW: AtomicUsize = AtomicUsize::new(0);
static UPDATE: AtomicUsize = AtomicUsize::new(0);
static REPORTED: AtomicBool = AtomicBool::new(false);

type SetView = unsafe extern "thiscall" fn(Ptr, Ptr, Ptr);
type ClientUpdate = unsafe extern "thiscall" fn(Ptr, Ptr, u32, u32);
type IndexOfEdict = unsafe extern "C" fn(Ptr) -> i32;

pub(super) const SET_VIEW: Edit = Edit::hook(
    0x0035_37AC,
    VIEW_RVA,
    || set_view as *const () as usize,
    &VIEW,
);
pub(super) const CLIENT_UPDATE: Edit = Edit::hook(
    0x0035_3840,
    UPDATE_RVA,
    || update as *const () as usize,
    &UPDATE,
);

pub(super) fn reset_report() {
    REPORTED.store(false, Ordering::Relaxed);
}

// Both engine methods abort with DLL_SetView when the saved player entity
// exists before its network client. Mirror their bounds check on restored maps.
unsafe fn missing_client(base: usize, player: Ptr, operation: &str) -> bool {
    if !RESTORED.load(Ordering::Acquire) {
        return false;
    }

    let index: IndexOfEdict = unsafe { std::mem::transmute(base + INDEX_OF_EDICT) };
    let slot = unsafe { index(player) };
    let count = unsafe { *((base + CLIENT_COUNT) as *const i32) };
    if (1..=count).contains(&slot) {
        return false;
    }

    if !REPORTED.swap(true, Ordering::Relaxed) {
        log(&format!(
            "checkpoint: skipped {operation} slot={slot} clients={count}"
        ));
    }
    true
}

unsafe extern "thiscall" fn set_view(engine: Ptr, player: Ptr, camera: Ptr) {
    let addr = VIEW.load(Ordering::Acquire);
    if !unsafe { missing_client(addr - VIEW_RVA, player, "SetView") } {
        let original: SetView = unsafe { std::mem::transmute(addr) };
        unsafe { original(engine, player, camera) };
    }
}

unsafe extern "thiscall" fn update(engine: Ptr, player: Ptr, first: u32, second: u32) {
    let addr = UPDATE.load(Ordering::Acquire);
    if !unsafe { missing_client(addr - UPDATE_RVA, player, "client update") } {
        let original: ClientUpdate = unsafe { std::mem::transmute(addr) };
        unsafe { original(engine, player, first, second) };
    }
}
