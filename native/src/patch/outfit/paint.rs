use super::super::Edit;
use super::looks::{LOOKS, Look};
use super::worn_by;
use crate::command::method;
use crate::talk::stage::lock;
use crate::{Ptr, Text};
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const BIND: usize = 0x001B_1C80;
const MATERIAL: usize = 4;
const FIND: usize = 0x2C / 4;
const REFRESH: usize = 0x40 / 4;
const SET: usize = 0x60 / 4;
const ENTITY: usize = 7;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static TOUCHED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

pub(super) const EDIT: Edit =
    Edit::hook(0x004D_F9C0, BIND, || bind as *const () as usize, &ORIGINAL);

const COLORS: [&CStr; 5] = [
    c"$color",
    c"$secondarycolor",
    c"$tertiarycolor",
    c"$quaternarycolor",
    c"$quinarycolor",
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Clothes,
    Eye(usize),
    Skin(usize),
}

fn part(name: &[u8]) -> Option<Part> {
    let last = name.rsplit(|&x| x == b'/' || x == b'\\').next()?;
    match last.to_ascii_lowercase().as_slice() {
        b"male_formal" | b"male_casual" | b"female_casual" => Some(Part::Clothes),
        b"eyeball_l" => Some(Part::Eye(0)),
        b"eyeball_r" => Some(Part::Eye(1)),
        b"male_head_01" | b"female_head_01" => Some(Part::Skin(0)),
        b"male_skin" | b"female_skin" => Some(Part::Skin(2)),
        b"female_hair_cards" => Some(Part::Skin(4)),
        _ => None,
    }
}

unsafe fn set(material: Ptr, name: &CStr, value: &CStr) {
    type Find = unsafe extern "thiscall" fn(Ptr, Text, *mut bool, bool) -> Ptr;
    type Set = unsafe extern "thiscall" fn(Ptr, Text);
    if value.is_empty() {
        return;
    }
    unsafe {
        let find: Find = std::mem::transmute(method(material, FIND));
        let variable = find(material, name.as_ptr(), std::ptr::null_mut(), true);
        if !variable.is_null() {
            let set: Set = std::mem::transmute(method(variable, SET));
            set(variable, value.as_ptr());
        }
    }
}

unsafe fn paint(material: Ptr, part: Part, look: &Look) {
    type Refresh = unsafe extern "thiscall" fn(Ptr);
    unsafe {
        match part {
            Part::Clothes => {
                for (name, value) in COLORS.into_iter().zip(look.paint) {
                    set(material, name, value);
                }
            }
            Part::Eye(side) => return set(material, c"$iris", look.eyes[side]),
            Part::Skin(at) => {
                set(material, c"$basetexture", look.skin[at]);
                set(material, c"$bumpmap", look.skin[at + 1]);
            }
        }
        let refresh: Refresh = std::mem::transmute(method(material, REFRESH));
        refresh(material);
    }
}

unsafe fn entity(who: Ptr) -> Option<Ptr> {
    type Get = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    if who.is_null() {
        return None;
    }
    unsafe {
        let unknown: Get = std::mem::transmute(method(who, 0));
        let unknown = unknown(who);
        if unknown.is_null() {
            return None;
        }
        let get: Get = std::mem::transmute(method(unknown, ENTITY));
        Some(get(unknown)).filter(|entity| !entity.is_null())
    }
}

fn usual(name: &[u8]) -> &'static Look {
    let female = name.windows(7).any(|x| x == b"female_");
    let key = if female { "carla" } else { "steve" };
    LOOKS
        .iter()
        .find(|look| look.key == key)
        .unwrap_or(&LOOKS[0])
}

unsafe extern "thiscall" fn bind(proxy: Ptr, who: Ptr) {
    type Bind = unsafe extern "thiscall" fn(Ptr, Ptr);
    type Name = unsafe extern "thiscall" fn(Ptr) -> Text;
    unsafe {
        let material = *proxy.byte_add(MATERIAL).cast::<Ptr>();
        let look = entity(who).and_then(worn_by);
        let touched = lock(&TOUCHED).contains(&(material as usize));
        if !material.is_null() && (look.is_some() || touched) {
            let name: Name = std::mem::transmute(method(material, 0));
            let name = CStr::from_ptr(name(material)).to_bytes();
            if let (Some(look), Some(part)) = (look, part(name)) {
                if !touched {
                    lock(&TOUCHED).push(material as usize);
                }
                return paint(material, part, look);
            }
            if look.is_none()
                && !who.is_null()
                && let Some(part) = part(name)
            {
                lock(&TOUCHED).retain(|&one| one != material as usize);
                paint(material, part, usual(name));
            }
        }
        let original: Bind = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
        original(proxy, who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_are_known_by_the_end_of_their_names() {
        let known = |name: &str| part(name.as_bytes());
        assert_eq!(
            known("models/characters/male/male_formal"),
            Some(Part::Clothes)
        );
        assert_eq!(known("models\\characters\\Eyeball_R"), Some(Part::Eye(1)));
        assert_eq!(
            known("models/characters/female/female_skin"),
            Some(Part::Skin(2))
        );
        assert_eq!(known("models/characters/eyeball_l_cheap"), None);
        assert_eq!(usual(b"models/characters/female/female_skin").key, "carla");
        assert_eq!(usual(b"models/characters/male/male_skin").key, "steve");
    }
}
