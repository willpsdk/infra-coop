use super::{Edit, player};
use crate::{Ptr, Text, session};
use std::ffi::CStr;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};

const FIND: usize = 0x0010_ED60;

static FIND_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Find = unsafe extern "thiscall" fn(Ptr, Ptr, Text, Ptr, Ptr, Ptr, Ptr) -> Ptr;

pub(super) const EDITS: &[Edit] = &[Edit::call(
    0x001D_296B,
    FIND,
    || find as *const () as usize,
    &FIND_ORIGINAL,
)];

fn after<T>(slot: usize, mut living: impl Iterator<Item = (usize, T)>) -> Option<T> {
    living
        .find(|&(other, _)| other > slot)
        .map(|(_, player)| player)
}

unsafe extern "thiscall" fn find(
    list: Ptr,
    start: Ptr,
    name: Text,
    searching: Ptr,
    activator: Ptr,
    caller: Ptr,
    filter: Ptr,
) -> Ptr {
    if session::coop_active()
        && !name.is_null()
        && unsafe { CStr::from_ptr(name) }
            .to_bytes()
            .eq_ignore_ascii_case(b"!player")
    {
        let slot = unsafe { player::slot_of_entity(start) };
        if slot == 0 && !start.is_null() {
            return null_mut();
        }
        let living =
            unsafe { player::everyone() }.filter(|&(_, player)| unsafe { player::alive(player) });
        return after(slot, living).unwrap_or(null_mut());
    }
    let original: Find = unsafe { std::mem::transmute(FIND_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(list, start, name, searching, activator, caller, filter) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_is_hurt_once() {
        let (mut slot, mut hurt) = (0, Vec::new());
        while let Some(next) = after(slot, [1, 2, 4].into_iter().map(|slot| (slot, slot))) {
            hurt.push(next);
            slot = next;
        }
        assert_eq!(hurt, [1, 2, 4]);
        assert_eq!(after(0, std::iter::empty::<(usize, usize)>()), None);
    }
}
