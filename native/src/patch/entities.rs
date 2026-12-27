//! The things in the world as this computer's own game sees them.

use crate::Ptr;

// client.dll 6905: the entity list, with a pointer and a serial number per slot.
const ENTITIES: usize = 0x005E_5C98;
const SLOTS: usize = 2048;
const SLOT: usize = 16;
const FIRST: usize = 4;
const PLAYER: usize = 0x004E_0B2C;

unsafe fn list(base: usize) -> Option<Ptr> {
    let list = unsafe { *((base + ENTITIES) as *const Ptr) };
    (!list.is_null()).then(|| unsafe { list.byte_add(FIRST) })
}

// The entity that a handle inside another stands for. The world itself is none.
pub(super) unsafe fn from_handle(base: usize, holder: Ptr, offset: usize) -> Option<Ptr> {
    let handle = unsafe { *holder.byte_add(offset).cast::<u32>() };
    let slot = (handle & 0xFFFF) as usize;
    if handle == u32::MAX || slot == 0 {
        return None;
    }
    let entry = unsafe { list(base)?.byte_add(slot * SLOT) };
    let (entity, serial) = unsafe { (*entry.cast::<Ptr>(), *entry.byte_add(4).cast::<u32>()) };
    (serial == handle >> 16 && !entity.is_null()).then_some(entity)
}

pub(super) unsafe fn all(base: usize) -> impl Iterator<Item = Ptr> {
    unsafe { all_from(base, 1) }
}

pub(super) unsafe fn all_from(base: usize, first: usize) -> impl Iterator<Item = Ptr> {
    unsafe { list(base) }
        .into_iter()
        .flat_map(move |list| {
            (first..SLOTS).map(move |slot| unsafe { *list.byte_add(slot * SLOT).cast::<Ptr>() })
        })
        .filter(|entity| !entity.is_null())
}

// Players have the slots with their own numbers.
pub(super) unsafe fn in_slot(base: usize, slot: usize) -> Option<Ptr> {
    let entity = unsafe { *list(base)?.byte_add(slot * SLOT).cast::<Ptr>() };
    (!entity.is_null() && unsafe { *entity.cast::<usize>() } == base + PLAYER).then_some(entity)
}
