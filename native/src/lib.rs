#[cfg(not(all(windows, target_arch = "x86", target_env = "msvc")))]
compile_error!("Build from native/ or pass --target i686-pc-windows-msvc");

mod callbacks;
mod checkpoint;
mod command;
mod console;
mod epic;
mod online;
mod patch;
mod room;
mod session;
mod steam;
mod talk;

use callbacks::*;
use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;
use std::ptr;

// Where the plugin is, inside the game's own folder.
fn plugin_folder() -> Option<PathBuf> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(name: Text) -> Ptr;
        fn GetModuleFileNameW(module: Ptr, name: *mut u16, size: u32) -> u32;
    }
    use std::os::windows::ffi::OsStringExt;
    let mut name = [0u16; 1024];
    let length = unsafe {
        let module = GetModuleHandleA(c"infra_mp.dll".as_ptr());
        GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32)
    };
    let path = PathBuf::from(std::ffi::OsString::from_wide(&name[..length as usize]));
    Some(path.parent()?.to_path_buf())
}

type Ptr = *mut c_void;
type Text = *const c_char;
type Factory = unsafe extern "C" fn(Text, *mut i32) -> Ptr;
type Simple = extern "thiscall" fn(Ptr);
type Entity = extern "thiscall" fn(Ptr, Ptr);

// INFRA build 6905 dispatches ClientFullyConnect at slot 10. Omitting it
// shifts every subsequent call and corrupts the x86 stack.
#[repr(C)]
struct Callbacks {
    load: unsafe extern "thiscall" fn(Ptr, Option<Factory>, Option<Factory>) -> bool,
    unload: Simple,
    pause: Simple,
    resume: Simple,
    description: extern "thiscall" fn(Ptr) -> Text,
    level_init: unsafe extern "thiscall" fn(Ptr, Text),
    server_activate: extern "thiscall" fn(Ptr, Ptr, i32, i32),
    game_frame: extern "thiscall" fn(Ptr, bool),
    level_shutdown: Simple,
    active: Entity,
    fully_connected: Entity,
    disconnect: Entity,
    put_in_server: unsafe extern "thiscall" fn(Ptr, Ptr, Text),
    command_client: extern "thiscall" fn(Ptr, i32),
    settings_changed: Entity,
    connect: unsafe extern "thiscall" fn(Ptr, *mut bool, Ptr, Text, Text, *mut c_char, i32) -> i32,
    client_command: extern "thiscall" fn(Ptr, Ptr, Ptr) -> i32,
    validated: extern "thiscall" fn(Ptr, Text, Text) -> i32,
    query_finished: extern "thiscall" fn(Ptr, i32, Ptr, i32, Text, Text),
    allocated: Entity,
    freed: Entity,
}

static PLUGIN: &Callbacks = &Callbacks {
    load,
    unload,
    pause,
    resume,
    description,
    level_init,
    server_activate,
    game_frame,
    level_shutdown,
    active,
    fully_connected,
    disconnect,
    put_in_server,
    command_client,
    settings_changed: ignore,
    connect,
    client_command,
    validated,
    query_finished,
    allocated: ignore,
    freed: ignore,
};

/// # Safety
/// Source supplies a terminated interface name and an optional writable result code.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn CreateInterface(name: Text, result: *mut i32) -> Ptr {
    let supported =
        !name.is_null() && unsafe { CStr::from_ptr(name) } == c"ISERVERPLUGINCALLBACKS003";
    if !result.is_null() {
        unsafe { result.write(i32::from(!supported)) };
    }
    if supported {
        ptr::addr_of!(PLUGIN).cast_mut().cast()
    } else {
        ptr::null_mut()
    }
}
