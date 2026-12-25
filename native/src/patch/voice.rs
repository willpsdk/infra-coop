//! Lets scripted scenes find someone to speak in co-op. The game resolves the
//! actor "Player" only when a single client can join, so with two every line of
//! Mark's that a map scripts is dropped ("unable to find actor named player").

use super::Edit;
use super::player::{self, GUEST, HOST};
use crate::{Ptr, Text};
use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};

// server.dll 6905: CSceneEntity's two ways of looking an actor up by name,
// FindNamedEntity and FindNamedEntityClosest.
const FIND: usize = 0x001F_8C80;
const CLOSEST: usize = 0x001F_70A0;
// CSceneEntity::m_hActivator, who set the scene off.
const ACTIVATOR: usize = 0x624;

static FIND_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CLOSEST_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Find = unsafe extern "thiscall" fn(Ptr, Text, Ptr, u32, u32) -> Ptr;
type Closest = unsafe extern "thiscall" fn(Ptr, Text, Ptr, u32, u32, u32) -> Ptr;

const fn find_slot(rva: usize) -> Edit {
    Edit::hook(rva, FIND, || find as *const () as usize, &FIND_ORIGINAL)
}

const fn closest_slot(rva: usize) -> Edit {
    Edit::hook(
        rva,
        CLOSEST,
        || closest as *const () as usize,
        &CLOSEST_ORIGINAL,
    )
}

// The same slots in CSceneEntity and CInstancedSceneEntity.
pub(super) const EDITS: &[Edit] = &[
    find_slot(0x0058_3034),
    closest_slot(0x0058_3038),
    find_slot(0x0058_3734),
    closest_slot(0x0058_3738),
];

fn means_player(name: &[u8]) -> bool {
    name.eq_ignore_ascii_case(b"Player") || name.eq_ignore_ascii_case(b"!player")
}

// A line has one speaker: whoever set it off, and otherwise the host.
unsafe fn speaker(scene: Ptr) -> Option<Ptr> {
    let activator = unsafe { *scene.byte_add(ACTIVATOR).cast::<u32>() };
    [HOST, GUEST]
        .into_iter()
        .filter_map(|slot| unsafe { player::connected(slot) })
        .find(|&p| unsafe { player::handle(p) } == activator)
        .or_else(|| unsafe { player::connected(HOST) })
}

// Fills in the player where the game gave up looking for one.
unsafe fn resolve(scene: Ptr, name: Text, found: Ptr) -> Ptr {
    if found.is_null()
        && !name.is_null()
        && means_player(unsafe { CStr::from_ptr(name) }.to_bytes())
    {
        return unsafe { speaker(scene) }.unwrap_or(found);
    }
    found
}

unsafe extern "thiscall" fn find(
    scene: Ptr,
    name: Text,
    actor: Ptr,
    flex_only: u32,
    use_clear: u32,
) -> Ptr {
    let original: Find = unsafe { std::mem::transmute(FIND_ORIGINAL.load(Ordering::Acquire)) };
    let found = unsafe { original(scene, name, actor, flex_only, use_clear) };
    unsafe { resolve(scene, name, found) }
}

unsafe extern "thiscall" fn closest(
    scene: Ptr,
    name: Text,
    actor: Ptr,
    third: u32,
    fourth: u32,
    fifth: u32,
) -> Ptr {
    let original: Closest =
        unsafe { std::mem::transmute(CLOSEST_ORIGINAL.load(Ordering::Acquire)) };
    let found = unsafe { original(scene, name, actor, third, fourth, fifth) };
    unsafe { resolve(scene, name, found) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_player_names_are_resolved() {
        assert!(means_player(b"Player") && means_player(b"!player"));
        assert!(!means_player(b"receptionist") && !means_player(b"!target1"));
    }
}
