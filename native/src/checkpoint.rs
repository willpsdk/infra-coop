use crate::{
    Ptr, Text,
    command::method,
    console::log,
    patch,
    patch::saves,
    session::{SESSION, is_coop},
};
use std::ffi::{CStr, CString};
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

// engine.dll 6905. The hidden ConVar is not necessarily in ICvar's public registry.
const OVERRIDE: usize = 0x0067_57E8;

// There is a save of this playthrough, not one from an earlier evening.
static READY: AtomicBool = AtomicBool::new(false);
// The next map continues this playthrough.
static KEEP: AtomicBool = AtomicBool::new(false);
static LOADING: AtomicBool = AtomicBool::new(false);
static AGED: AtomicBool = AtomicBool::new(false);
const NEWEST: &CStr = c"autosave";
const OLDER: &CStr = c"autosave01";
// What this playthrough last saved or loaded.
static LAST: Mutex<Option<CString>> = Mutex::new(None);

pub(crate) fn ready() -> bool {
    READY.load(Ordering::Acquire)
}

pub(crate) fn keep() {
    KEEP.store(true, Ordering::Release);
}

pub(crate) fn loading() -> bool {
    LOADING.load(Ordering::Acquire)
}

// Returns whether the starting map comes from a co-op save.
pub(crate) fn level_init() -> bool {
    let restored = LOADING.swap(false, Ordering::AcqRel);
    if !KEEP.swap(false, Ordering::AcqRel) && !restored {
        READY.store(false, Ordering::Release);
    }
    restored
}

fn save_name(path: &CStr) -> Option<CString> {
    let name = path
        .to_bytes()
        .rsplit(|b| matches!(b, b'/' | b'\\'))
        .next()?;
    let name = name.strip_suffix(b".sav").unwrap_or(name);
    (!name.is_empty())
        .then(|| CString::new(name).ok())
        .flatten()
}

// A co-op save was made, by the team or by the host.
pub(crate) fn remember(path: &CStr) {
    if let (Some(name), Ok(mut last)) = (save_name(path), LAST.lock()) {
        log(&format!("checkpoint: {}", name.to_string_lossy()));
        *last = Some(name);
        READY.store(true, Ordering::Release);
    }
}

fn ages(new: Option<&CStr>, last: Option<&CStr>, same_playthrough: bool, before: bool) -> bool {
    if new == Some(NEWEST) {
        same_playthrough && last == Some(NEWEST)
    } else {
        before
    }
}

pub(crate) fn saved(path: &CStr) {
    let new = save_name(path);
    if let Ok(last) = LAST.lock() {
        let before = AGED.load(Ordering::Acquire);
        let aged = ages(new.as_deref(), last.as_deref(), ready(), before);
        AGED.store(aged, Ordering::Release);
    }
    remember(path);
}

pub(crate) fn go_back() -> bool {
    let known = AGED.swap(false, Ordering::AcqRel);
    if !known || !OLDER.to_str().is_ok_and(saves::exists) {
        return false;
    }
    LAST.lock()
        .map(|mut last| *last = Some(OLDER.into()))
        .is_ok()
}

// The engine starts loading a save. Co-op saves open a game for several.
pub(crate) fn starts_loading(path: &CStr) -> bool {
    let coop = saves::coop();
    LOADING.store(coop, Ordering::Release);
    if coop {
        remember(path);
    }
    coop
}

pub(crate) fn failed_loading() {
    LOADING.store(false, Ordering::Release);
}

// Lets the game's own save and load commands through in a co-op game.
pub(crate) fn allow(coop: bool) {
    if let Some(base) = patch::engine_base() {
        let var = (base + OVERRIDE) as Ptr;
        let set: SetInt = unsafe { std::mem::transmute(method(var, 16)) };
        unsafe { set(var, i32::from(coop)) };
    }
}

type GetInt = unsafe extern "thiscall" fn(Ptr) -> i32;
type SetInt = unsafe extern "thiscall" fn(Ptr, i32);
type Invoke = unsafe extern "C" fn(&Arguments);

// Both stock callbacks read only argc and argv. The strings live for the whole call.
#[repr(C)]
struct Arguments {
    argc: i32,
    _buffers: [u8; 1028],
    argv: [Text; 64],
}

const _: () = assert!(std::mem::offset_of!(Arguments, argv) == 0x408);

impl Arguments {
    fn new(words: &[&CStr]) -> Self {
        let mut argv = [ptr::null(); 64];
        for (arg, word) in argv.iter_mut().zip(words) {
            *arg = word.as_ptr();
        }
        Self {
            argc: words.len() as i32,
            _buffers: [0; 1028],
            argv,
        }
    }
}

// One word of a console command.
pub(crate) unsafe fn argument(args: Ptr, index: usize) -> Option<String> {
    let args = unsafe { &*args.cast::<Arguments>() };
    let word = *args.argv.get(index)?;
    (index < args.argc as usize && !word.is_null()).then(|| {
        unsafe { CStr::from_ptr(word) }
            .to_string_lossy()
            .into_owned()
    })
}

pub extern "C" fn save(_: Ptr) {
    run(0x0019_0E90, &[c"save", c"autosave", c"wait"]);
}

pub extern "C" fn load(_: Ptr) {
    if !patch::restore::available() {
        log("checkpoint: reconnect hook unavailable, skipping load");
        return;
    }
    let last = LAST.lock().ok().and_then(|last| last.clone());
    let last = last.filter(|_| ready());

    // From here on the engine looks among the co-op saves.
    LOADING.store(true, Ordering::Release);
    saves::find();
    let name = last
        .filter(|name| name.to_str().is_ok_and(saves::exists))
        .or_else(|| CString::new(saves::all().into_iter().next()?).ok());
    let Some(name) = name else {
        log("checkpoint: there is no co-op save yet");
        return failed_loading();
    };
    if !run(0x0018_E240, &[c"load", &name]) {
        failed_loading();
    }
}

fn host_active(loading: bool) -> bool {
    SESSION.lock().ok().is_some_and(|session| {
        session.as_ref().is_some_and(|s| match s.map.as_str() {
            "main_menu" => loading,
            "" => false,
            _ => is_coop(s.capacity),
        })
    })
}

fn run(callback: usize, words: &[&CStr]) -> bool {
    if !host_active(words[0] == c"load") {
        log("checkpoint: start a co-op map and run the command on the host");
        return false;
    }
    let Some(base) = patch::engine_base() else {
        log("checkpoint: unsupported engine build");
        return false;
    };
    let invoke: Invoke = unsafe { std::mem::transmute(base + callback) };
    unsafe { dispatch((base + OVERRIDE) as Ptr, invoke, &Arguments::new(words)) }
}

unsafe fn dispatch(var: Ptr, invoke: Invoke, args: &Arguments) -> bool {
    let get: GetInt = unsafe { std::mem::transmute(method(var, 13)) };
    let set: SetInt = unsafe { std::mem::transmute(method(var, 16)) };
    let previous = unsafe { get(var) };

    unsafe {
        if previous == 0 {
            set(var, 1);
        }
        let enabled = get(var) != 0;
        if enabled {
            invoke(args);
        } else {
            log("checkpoint: save_multiplayer_override unavailable");
        }
        if previous == 0 {
            set(var, previous);
        }
        enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_are_known_by_their_bare_name() {
        for path in [
            c"slot_2",
            c"slot_2.sav",
            c"SAVE/1/coop/slot_2.sav",
            c"SAVE\\slot_2",
        ] {
            assert_eq!(save_name(path).as_deref(), Some(c"slot_2"));
        }
        assert_eq!(save_name(c"SAVE/"), None);
    }

    #[test]
    fn only_a_checkpoint_of_this_playthrough_is_gone_back_to() {
        let (new, quick) = (Some(NEWEST), Some(c"quick"));
        assert!(ages(new, new, true, false));
        assert!(!ages(new, new, false, true));
        assert!(!ages(new, quick, true, true));
        assert!(!ages(new, Some(OLDER), true, false));
        assert!(ages(quick, new, true, true));
    }
}
