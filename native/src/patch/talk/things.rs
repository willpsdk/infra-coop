//! What in the world stands in the way of sound without being part of the map,
//! as this computer's own game sees it: doors, lifts, trains, large objects. And
//! where the files are that the game was built from.

use super::super::player::PLAYERS;
use super::super::{client_base, entities};
use crate::command::method;
use crate::talk::crew::Thing;
use crate::{CStr, Ptr, Text};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Arc;

type Vec3 = [f32; 3];

// client.dll 6905.
const MODELS: usize = 0x0065_3738;
const MODEL_OF: usize = 1;
const NAME_OF: usize = 3;
// C_BaseEntity
const MODEL: usize = 0x350;
const EFFECTS: usize = 0xE8;
const EF_NODRAW: u32 = 0x20;
// Its CCollisionProperty: the box around it, and how solid it is.
const LOW: usize = 0x418;
const HIGH: usize = 0x424;
const SOLID_FLAGS: usize = 0x430;
const SOLID_KIND: usize = 0x432;
const NOT_SOLID: u16 = 4;
const ABS_ORIGIN: usize = 10;
const ABS_ANGLES: usize = 11;

// Smaller things than this, in units, do not keep any sound of a voice away.
const SMALL: f32 = 30.0;
const FAR: f32 = 2500.0;

/// Remembers what the models are called.
#[derive(Default)]
pub(super) struct Names(HashMap<i16, Option<Arc<str>>>);

impl Names {
    unsafe fn get(&mut self, base: usize, model: i16) -> Option<Arc<str>> {
        type Model = unsafe extern "thiscall" fn(Ptr, i32) -> Ptr;
        type Name = unsafe extern "thiscall" fn(Ptr, Ptr) -> Text;
        let find = || unsafe {
            let info = *((base + MODELS) as *const Ptr);
            if info.is_null() {
                return None;
            }
            let get: Model = std::mem::transmute(method(info, MODEL_OF));
            let model = get(info, i32::from(model));
            if model.is_null() {
                return None;
            }
            let name: Name = std::mem::transmute(method(info, NAME_OF));
            let name = name(info, model);
            if name.is_null() {
                return None;
            }
            let name = CStr::from_ptr(name).to_string_lossy().to_ascii_lowercase();
            (name.starts_with('*') || name.ends_with(".mdl")).then(|| Arc::from(name.as_str()))
        };
        self.0.entry(model).or_insert_with(find).clone()
    }
}

fn apart(a: &Vec3, b: &Vec3) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

// Everything solid that is near one of these places.
pub(super) unsafe fn around(names: &mut Names, places: &[Vec3]) -> Vec<Thing> {
    type Get = unsafe extern "thiscall" fn(Ptr) -> *const Vec3;
    let Some(base) = client_base() else {
        return Vec::new();
    };
    let mut things = Vec::new();
    // The first ones are the players.
    for entity in unsafe { entities::all_from(base, PLAYERS + 1) } {
        unsafe {
            let read = |offset: usize| entity.byte_add(offset);
            let model = *read(MODEL).cast::<i16>();
            let hidden = *read(EFFECTS).cast::<u32>() & EF_NODRAW != 0;
            let passable = *read(SOLID_FLAGS).cast::<u16>() & NOT_SOLID != 0;
            if model <= 1 || hidden || passable || *read(SOLID_KIND).cast::<u8>() == 0 {
                continue;
            }
            let (low, high) = (*read(LOW).cast::<Vec3>(), *read(HIGH).cast::<Vec3>());
            let size = apart(&low, &high);
            if !(SMALL..1e5).contains(&size) {
                continue;
            }
            let get = |index: usize| {
                let get: Get = std::mem::transmute(method(entity, index));
                *get(entity)
            };
            let origin = get(ABS_ORIGIN);
            // Parts of the map have their middle where they were built.
            let middle = std::array::from_fn(|i| origin[i] + 0.5 * (low[i] + high[i]));
            if !places.iter().any(|at| apart(at, &middle) < FAR + size) {
                continue;
            }
            if let Some(model) = names.get(base, model) {
                things.push(Thing {
                    model,
                    origin,
                    angles: get(ABS_ANGLES),
                });
            }
        }
    }
    things
}

// Where the game looks for its files, in that order.
pub(super) fn folders() -> Vec<PathBuf> {
    let mut found = unsafe { searched() }.unwrap_or_default();
    found.retain(|folder| folder.is_dir());
    if found.is_empty()
        && let Some(game) = crate::plugin_folder().and_then(|own| Some(own.parent()?.to_path_buf()))
    {
        found.push(game);
    }
    found
}

unsafe fn searched() -> Option<Vec<PathBuf>> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(name: Text) -> Ptr;
        fn GetProcAddress(module: Ptr, name: Text) -> *const c_void;
    }
    // IFileSystem::GetSearchPath
    const SEARCH_PATH: usize = 16;
    type Factory = unsafe extern "C" fn(Text, *mut i32) -> Ptr;
    type Get = unsafe extern "thiscall" fn(Ptr, Text, bool, *mut u8, i32) -> i32;
    unsafe {
        let module = GetModuleHandleA(c"filesystem_stdio.dll".as_ptr());
        if module.is_null() {
            return None;
        }
        let factory = GetProcAddress(module, c"CreateInterface".as_ptr());
        if factory.is_null() {
            return None;
        }
        let factory: Factory = std::mem::transmute(factory);
        let files = factory(c"VFileSystem017".as_ptr(), std::ptr::null_mut());
        if files.is_null() {
            return None;
        }
        let get: Get = std::mem::transmute(method(files, SEARCH_PATH));
        let mut text = vec![0u8; 16384];
        get(
            files,
            c"GAME".as_ptr(),
            false,
            text.as_mut_ptr(),
            text.len() as i32 - 1,
        );
        Some(split(
            &CStr::from_bytes_until_nul(&text).ok()?.to_string_lossy(),
        ))
    }
}

fn split(text: &str) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for folder in text.split(';').map(str::trim) {
        let folder = PathBuf::from(folder);
        if !folder.as_os_str().is_empty() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_in_order_and_once() {
        let found = split(r"C:\game\infra\;C:\game\more maps\;C:\game\infra\;");
        assert_eq!(
            found,
            [
                PathBuf::from(r"C:\game\infra\"),
                PathBuf::from(r"C:\game\more maps\")
            ]
        );
    }
}
