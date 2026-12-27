use super::super::{Edit, client_base, engine_base, menu};
use crate::{Ptr, Text, command::method};
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const ENGINE: usize = 0x0065_371C;
const KEY_FOR: usize = 0x54 / 4;
const BOUND_TO: usize = 0x58 / 4;
const SET_KEY: usize = 0x0019_68F0;
const KEY_X: i32 = 34;

static OPTIONS_LOAD: AtomicUsize = AtomicUsize::new(0);
static READY: AtomicBool = AtomicBool::new(false);

pub(in crate::patch) const EDITS: &[Edit] = &[Edit::hook(
    0x004F_1510,
    0x003C_25F0,
    || options_load as *const () as usize,
    &OPTIONS_LOAD,
)];

pub(in crate::patch) fn settings_page(page: &str) -> Option<&'static CStr> {
    match page {
        "scripts/screens/infra_menu_options_controls.res" => {
            Some(c"scripts/screens/infra_mp_options_controls.res")
        }
        "scripts/screens/infra_phone_options_controls.res" => {
            Some(c"scripts/screens/infra_mp_phone_options_controls.res")
        }
        "scripts/screens/infra_menu_options_audio.res" => {
            Some(c"scripts/screens/infra_mp_options_audio.res")
        }
        "scripts/screens/infra_phone_options_audio.res" => {
            Some(c"scripts/screens/infra_mp_phone_options_audio.res")
        }
        _ => None,
    }
}

pub(in crate::patch) unsafe fn load_settings(
    original: menu::LoadSettings,
    this: Ptr,
    file: Text,
    path: Text,
    keys: Ptr,
    when: Ptr,
) {
    match settings_page(&unsafe { menu::text(file) }).filter(|_| menu::installed()) {
        Some(page) => unsafe {
            bind();
            original(this, page.as_ptr(), path, std::ptr::null_mut(), when);
        },
        None => unsafe { original(this, file, path, keys, when) },
    }
}

unsafe extern "thiscall" fn options_load(this: Ptr, file: Text, path: Text, keys: Ptr, when: Ptr) {
    unsafe {
        let original: menu::LoadSettings =
            std::mem::transmute(OPTIONS_LOAD.load(Ordering::Acquire));
        load_settings(original, this, file, path, keys, when);
    }
}

unsafe fn engine() -> Option<Ptr> {
    let engine = unsafe { *((client_base()? + ENGINE) as *const Ptr) };
    (!engine.is_null()).then_some(engine)
}

unsafe fn key_for(engine: Ptr, command: &CStr) -> bool {
    type KeyFor = unsafe extern "thiscall" fn(Ptr, Text) -> Text;
    unsafe {
        let key: KeyFor = std::mem::transmute(method(engine, KEY_FOR));
        !key(engine, command.as_ptr()).is_null()
    }
}

unsafe fn bind() {
    type BoundTo = unsafe extern "thiscall" fn(Ptr, i32) -> Text;
    type SetKey = unsafe extern "C" fn(i32, Text);
    unsafe {
        let Some(engine) = engine() else { return };
        if key_for(engine, super::COMMAND) {
            return;
        }
        let bound: BoundTo = std::mem::transmute(method(engine, BOUND_TO));
        let current = bound(engine, KEY_X);
        if !current.is_null() && *current != 0 {
            return;
        }
        if let Some(base) = engine_base() {
            let set: SetKey = std::mem::transmute(base + SET_KEY);
            set(KEY_X, super::COMMAND.as_ptr());
        }
    }
}

pub(crate) fn tick() {
    if READY.load(Ordering::Acquire) {
        return;
    }
    unsafe {
        let Some(engine) = engine() else { return };
        if !key_for(engine, c"+forward") || READY.swap(true, Ordering::AcqRel) {
            return;
        }
        bind();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_keys_and_the_sound_have_other_pages() {
        for page in [
            "infra_menu_options_controls",
            "infra_phone_options_controls",
            "infra_menu_options_audio",
            "infra_phone_options_audio",
        ] {
            assert!(settings_page(&format!("scripts/screens/{page}.res")).is_some());
        }
        assert!(settings_page("scripts/screens/infra_phone_options.res").is_none());
    }
}
