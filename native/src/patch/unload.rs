use super::{Edit, engine_base};
use crate::{Ptr, command::method, console::log};
use std::sync::atomic::{AtomicUsize, Ordering};

// engine.dll 6905.
const SET_SIGNON_STATE: usize = 0x000A_2C50;
const SERVER_STATE: usize = 0x0063_FB5C;
const MODEL_LOADER: usize = 0x0040_F91C;
// IModelLoader::PurgeUnusedModels, frees the unused textures as well.
const PURGE: usize = 0x30 / 4;
// SIGNONSTATE_NEW: the previous map is closed, the next one has not loaded yet.
const NEW: i32 = 3;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type SetState = unsafe extern "thiscall" fn(Ptr, i32, i32, Ptr) -> bool;

pub(super) const EDITS: &[Edit] = &[Edit::hook(
    0x0034_0050,
    SET_SIGNON_STATE,
    || set_state as *const () as usize,
    &ORIGINAL,
)];

// A client frees the previous map only once the next one has loaded. For a moment
// it needs room for both, and INFRA's later maps fill most of a 32-bit process on
// their own: the guest ran out of memory on the second or third level change. The
// host's server cleans up before the map loads, so do the same here.
unsafe extern "thiscall" fn set_state(client: Ptr, state: i32, count: i32, message: Ptr) -> bool {
    if state == NEW
        && let Some(base) = engine_base()
        && unsafe { *((base + SERVER_STATE) as *const i32) } == 0
    {
        let loader = unsafe { *((base + MODEL_LOADER) as *const Ptr) };
        if !loader.is_null() {
            type Purge = unsafe extern "thiscall" fn(Ptr);
            let purge: Purge = unsafe { std::mem::transmute(method(loader, PURGE)) };
            unsafe { purge(loader) };
            log("unload: freed the previous map");
        }
    }
    let original: SetState = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(client, state, count, message) }
}
