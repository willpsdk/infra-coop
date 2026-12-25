use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::OnceLock;

type Msg = unsafe extern "C" fn(*const c_char, ...);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *const c_void;
}

pub fn module_loaded(name: &CStr) -> bool {
    unsafe { !GetModuleHandleA(name.as_ptr()).is_null() }
}

fn resolve() -> Option<Msg> {
    // tier0 belongs to Source. Do not load another copy or free its handle.
    unsafe {
        let module = GetModuleHandleA(c"tier0.dll".as_ptr());
        if module.is_null() {
            return None;
        }
        let address = GetProcAddress(module, c"Msg".as_ptr());
        if address.is_null() {
            return None;
        }
        Some(std::mem::transmute::<*const c_void, Msg>(address))
    }
}

pub fn log(text: &str) {
    static MSG: OnceLock<Option<Msg>> = OnceLock::new();
    let Ok(line) = CString::new(text) else { return };
    if let Some(msg) = MSG.get_or_init(resolve) {
        unsafe { msg(c"[infra_mp] %s\n".as_ptr(), line.as_ptr()) };
    } else {
        eprintln!("[infra_mp] {text}");
    }
}
