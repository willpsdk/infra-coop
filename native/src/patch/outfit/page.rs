use super::super::talk::choice::{chosen, offer, put};
use super::super::{client_base, menu};
use super::{Outfit, characters, choose, hats, own};
use crate::Ptr;
use crate::talk::stage::lock;
use std::ffi::{CStr, CString};
use std::sync::Mutex;

const INIT: usize = 0x0016_CE00;
const IMAGE: usize = 0x015C;
const OWNER: usize = 0x30;
const CHARACTER: &CStr = c"button_character";
const HAT: &CStr = c"button_hat";
const PICTURE: &CStr = c"picture";

static FILLED: Mutex<Option<usize>> = Mutex::new(None);
static PICTURED: Mutex<Option<(usize, Outfit)>> = Mutex::new(None);

pub(in crate::patch) fn leave() {
    *lock(&FILLED) = None;
    *lock(&PICTURED) = None;
}

unsafe fn rows(page: Ptr) -> Option<[Ptr; 2]> {
    unsafe { Some([menu::child(page, CHARACTER)?, menu::child(page, HAT)?]) }
}

pub(in crate::patch) unsafe fn fill(page: Ptr) {
    unsafe {
        if let Some([character, hat]) = rows(page) {
            offer(character, characters());
            offer(hat, hats());
        }
    }
}

pub(in crate::patch) unsafe fn show(page: Ptr) {
    let outfit = own().known();
    unsafe {
        if let Some([character, hat]) = rows(page) {
            put(character, outfit.character.into());
            put(hat, outfit.hat.into());
            *lock(&FILLED) = Some(character as usize);
            *lock(&PICTURED) = None;
        }
    }
}

fn picture(outfit: Outfit) -> String {
    format!("vgui/infra_mp/outfit_{}_{}", outfit.character, outfit.hat)
}

unsafe fn draw(picture_panel: Ptr, outfit: Outfit) {
    type Init = unsafe extern "thiscall" fn(Ptr, u32, *const std::ffi::c_char) -> bool;
    let Some(base) = client_base() else { return };
    let Ok(name) = CString::new(picture(outfit)) else {
        return;
    };
    unsafe {
        let image = picture_panel.byte_add(IMAGE).cast::<Ptr>().read_unaligned();
        if image.is_null() {
            return;
        }
        let owner = image.byte_add(OWNER).cast::<u32>().read_unaligned();
        let init: Init = std::mem::transmute(base + INIT);
        init(image, owner, name.as_ptr());
    }
}

pub(in crate::patch) unsafe fn read(screen: Ptr) {
    unsafe {
        let Some([character, hat]) = rows(screen) else {
            return;
        };
        if *lock(&FILLED) != Some(character as usize) {
            return;
        }
        let (Some(character), Some(hat)) = (chosen(character), chosen(hat)) else {
            return;
        };
        let place = |key: i32| u8::try_from(key).unwrap_or(0);
        let outfit = Outfit {
            character: place(character),
            hat: place(hat),
        }
        .known();
        choose(outfit);
        let Some(panel) = menu::child(screen, PICTURE) else {
            return;
        };
        let now = Some((panel as usize, outfit));
        if *lock(&PICTURED) != now {
            draw(panel, outfit);
            *lock(&PICTURED) = now;
        }
    }
}

fn turned(key: i32, by: i32, all: usize) -> i32 {
    (key + by).rem_euclid(all as i32)
}

pub(in crate::patch) unsafe fn step(screen: Ptr, by: i32) {
    unsafe {
        let Some([character, hat]) = rows(screen) else {
            return;
        };
        let all = [(character, characters().count()), (hat, hats().count())];
        for (row, all) in all {
            if menu::armed(row)
                && let Some(key) = chosen(row)
            {
                put(row, turned(key, by, all));
            }
        }
        read(screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_ends_meet() {
        assert_eq!(turned(0, -1, 12), 11);
        assert_eq!(turned(11, 1, 12), 0);
        assert_eq!(turned(4, 1, 12), 5);
    }

    #[test]
    fn every_outfit_has_a_picture() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/outfit/materials");
        for character in 0..characters().count() as u8 {
            for hat in 0..hats().count() as u8 {
                let file = folder.join(picture(Outfit { character, hat }));
                for end in ["vmt", "vtf"] {
                    assert!(file.with_extension(end).is_file(), "{file:?} {end}");
                }
            }
        }
    }
}
