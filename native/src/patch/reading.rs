//! Lets every player read a document. INFRA shows one through a camera that it
//! gives to "the local player", which on a server is always the host: when the
//! guest opened a note, the host saw it. A document also remembers only a single
//! camera, so nobody else could open it in the meantime.

use super::player::{self, HOST, PLAYERS};
use super::{Edit, cameras, climb, story};
use crate::{Ptr, Text, command::method, console::log, session};
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// server.dll 6905.
const USE_DOCUMENT: usize = 0x0029_5790;
const PLAYER_USE: usize = 0x002A_05A0;
const ACCEPT_INPUT: usize = 0x000B_C360;
const THINK: usize = 0x0002_D710;
const SET_DOCUMENT: usize = 0x002A_1020;
const CLOSE: usize = 0x0029_5380;
const DISABLE: usize = 0x002A_6E90;
// CINFRAViewControl: whether it is on its way back.
const REVERSED: usize = 0x3D0;
// CINFRADocument's camera and CINFRA_Player's open document, both handles.
const CAMERA: usize = 0x4B8;
const DOCUMENT: usize = 0x1840;
const NONE: u32 = u32::MAX;

static USE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static PLAYER_USE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static INPUT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static THINK_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CLOSE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static WARNING: AtomicUsize = AtomicUsize::new(0);
static WARNING_HOST: AtomicUsize = AtomicUsize::new(0);

type Use = unsafe extern "thiscall" fn(Ptr, Ptr, Ptr, i32, f32);
type Plain = unsafe extern "thiscall" fn(Ptr);
type Close = unsafe extern "thiscall" fn(Ptr, Ptr);
type SetDocument = unsafe extern "thiscall" fn(Ptr, Ptr);
// variant_t, passed by value.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Variant(pub [u32; 5]);
// FIELD_STRING
const STRING: u32 = 2;
// CBaseEntity::AcceptInput
const INPUT_SLOT: usize = 0xA0 / 4;
type Input = unsafe extern "thiscall" fn(Ptr, Text, Ptr, Ptr, Variant, i32) -> bool;

// UTIL_GetLocalPlayer gives up with a warning when more than one can play. Its
// warning makes room for a jump to `local_player`.
pub(super) const LOCAL_PLAYER: &[Edit] = &[
    Edit::bytes(0x0023_CCEC, &[0x7E, 0x12, 0xA1], &[0x90, 0x90, 0xB8]),
    Edit::hook(
        0x0023_CCEF,
        0x007C_3C40,
        || local_player as *const () as usize,
        &WARNING,
    ),
    Edit::bytes(0x0023_CCF3, &[0x8B, 0x50, 0x34], &[0xFF, 0xE0, 0x90]),
    // UTIL_GetListenServerHost, which picks who comments on the document.
    Edit::bytes(0x0023_CD3F, &[0x74, 0x11, 0x68], &[0x90, 0x90, 0xB8]),
    Edit::hook(
        0x0023_CD42,
        0x0059_AA40,
        || local_player as *const () as usize,
        &WARNING_HOST,
    ),
    Edit::bytes(0x0023_CD46, &[0xFF, 0x15], &[0xFF, 0xE0]),
];

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x005B_9F68,
        USE_DOCUMENT,
        || use_document as *const () as usize,
        &USE_ORIGINAL,
    ),
    Edit::hook(
        0x005B_F958,
        PLAYER_USE,
        || player_use as *const () as usize,
        &PLAYER_USE_ORIGINAL,
    ),
    // A document closes on the use key, and on a console command that the client
    // sends for the other keys.
    Edit::call(
        0x002A_0619,
        CLOSE,
        || close as *const () as usize,
        &CLOSE_ORIGINAL,
    ),
    Edit::call(
        0x0029_57F1,
        CLOSE,
        || close as *const () as usize,
        &CLOSE_ORIGINAL,
    ),
    // The map takes it away.
    Edit::call(
        0x0029_56E4,
        CLOSE,
        || close as *const () as usize,
        &CLOSE_ORIGINAL,
    ),
    // CINFRAViewControl
    Edit::hook(
        0x005C_3624,
        ACCEPT_INPUT,
        || input as *const () as usize,
        &INPUT_ORIGINAL,
    ),
    Edit::hook(
        0x005C_3650,
        THINK,
        || think as *const () as usize,
        &THINK_ORIGINAL,
    ),
];

// Who the game currently works for, if not the host.
static ACTING: AtomicUsize = AtomicUsize::new(0);
// The camera through which each player reads.
static CAMERAS: Mutex<[u32; PLAYERS]> = Mutex::new([NONE; PLAYERS]);
// Since when someone looks at a document that they no longer have open.
static STUCK: Mutex<[Option<Instant>; PLAYERS]> = Mutex::new([None; PLAYERS]);
// A closing one takes a moment to turn its camera around.
const STUCK_FOR: Duration = Duration::from_millis(500);

pub(crate) fn begin() {
    ACTING.store(0, Ordering::Release);
    climb::begin();
    if let Ok(mut cameras) = CAMERAS.lock() {
        *cameras = [NONE; PLAYERS];
    }
    if let Ok(mut stuck) = STUCK.lock() {
        *stuck = [None; PLAYERS];
    }
}

unsafe extern "C" fn local_player() -> Ptr {
    match ACTING.load(Ordering::Acquire) {
        0 => unsafe { player::in_slot(HOST) }.unwrap_or(std::ptr::null_mut()),
        acting => acting as Ptr,
    }
}

pub(super) fn acting_for<T>(player: Ptr, run: impl FnOnce() -> T) -> T {
    let before = ACTING.swap(player as usize, Ordering::AcqRel);
    let result = run();
    ACTING.store(before, Ordering::Release);
    result
}

pub(super) fn acting() -> Option<Ptr> {
    match ACTING.load(Ordering::Acquire) {
        0 => None,
        acting => Some(acting as Ptr),
    }
}

fn camera_of(slot: usize) -> u32 {
    CAMERAS.lock().map_or(NONE, |cameras| cameras[slot - 1])
}

fn set_camera(slot: usize, camera: u32) {
    if let Ok(mut cameras) = CAMERAS.lock() {
        cameras[slot - 1] = camera;
    }
}

unsafe fn field(entity: Ptr, offset: usize) -> *mut u32 {
    unsafe { entity.byte_add(offset).cast() }
}

unsafe extern "thiscall" fn use_document(
    document: Ptr,
    activator: Ptr,
    caller: Ptr,
    kind: i32,
    value: f32,
) {
    let original: Use = unsafe { std::mem::transmute(USE_ORIGINAL.load(Ordering::Acquire)) };
    let slot = unsafe { player::slot_of_entity(activator) };
    if slot == 0 || !session::coop_active() {
        return unsafe { original(document, activator, caller, kind, value) };
    }
    // The game does nothing while the camera it finds here still exists, which
    // must only be true of this reader's own one.
    unsafe { *field(document, CAMERA) = camera_of(slot) };
    acting_for(activator, || unsafe {
        original(document, activator, caller, kind, value);
    });
    set_camera(slot, unsafe { *field(document, CAMERA) });
}

unsafe extern "thiscall" fn player_use(this: Ptr) {
    let original: Plain =
        unsafe { std::mem::transmute(PLAYER_USE_ORIGINAL.load(Ordering::Acquire)) };
    let slot = unsafe { player::slot_of_entity(this) };
    if slot == 0 || !session::coop_active() {
        return unsafe { original(this) };
    }
    match unsafe { player::from_handle(*field(this, DOCUMENT)) } {
        Some(document) => {
            unsafe { find_camera(document, this, slot) };
        }
        None => unsafe { let_go(this, slot) },
    }
    acting_for(this, || unsafe { original(this) });
}

// A document only knows the camera of whoever opened it last. Gives it the one
// of this reader. False if that is gone, and the document with it.
unsafe fn find_camera(document: Ptr, player: Ptr, slot: usize) -> bool {
    let there = |camera: u32| unsafe { player::from_handle(camera) }.is_some();
    // A game saved with a document open brings its camera back.
    let found = unsafe { *field(document, CAMERA) };
    let taken = player::slots().any(|other| other != slot && camera_of(other) == found);
    if !there(camera_of(slot)) && there(found) && !taken {
        set_camera(slot, found);
    }
    let camera = camera_of(slot);
    if there(camera) {
        unsafe { *field(document, CAMERA) = camera };
        return true;
    }
    if let Some(base) = player::server() {
        // The use key would do nothing from here on.
        let set: SetDocument = unsafe { std::mem::transmute(base + SET_DOCUMENT) };
        unsafe { set(player, std::ptr::null_mut()) };
    }
    false
}

// Closing with someone else's camera in the document would send that one back
// and leave this reader in front of it for good.
unsafe extern "thiscall" fn close(document: Ptr, player: Ptr) {
    let original: Close = unsafe { std::mem::transmute(CLOSE_ORIGINAL.load(Ordering::Acquire)) };
    let slot = unsafe { player::slot_of_entity(player) };
    if slot == 0 || !session::coop_active() {
        return unsafe { original(document, player) };
    }
    if unsafe { find_camera(document, player, slot) } {
        acting_for(player, || unsafe { original(document, player) });
    }
}

// Whoever still looks at a document that is closed gets their eyes back.
unsafe fn let_go(player: Ptr, slot: usize) {
    let view = unsafe { cameras::view(player) };
    let camera = unsafe { player::from_handle(view) }
        .filter(|_| view == camera_of(slot))
        .filter(|camera| !unsafe { *camera.byte_add(REVERSED).cast::<bool>() });
    let now = Instant::now();
    let over = STUCK.lock().is_ok_and(|mut stuck| {
        let since = &mut stuck[slot - 1];
        if camera.is_none() {
            *since = None;
        }
        camera.is_some() && now.duration_since(*since.get_or_insert(now)) >= STUCK_FOR
    });
    if let (true, Some(camera), Some(base)) = (over, camera, player::server()) {
        let disable: Plain = unsafe { std::mem::transmute(base + DISABLE) };
        acting_for(player, || unsafe { disable(camera) });
        log("reading: a closed document lets go of its reader");
    }
}

// Someone sends an input to something in the map.
pub(super) unsafe fn tell(entity: Ptr, input: &CStr, player: Ptr) {
    let run: Input = unsafe { std::mem::transmute(method(entity, INPUT_SLOT)) };
    // Nothing, as FIELD_VOID with an empty handle.
    let value = Variant([0, 0, 0, NONE, 0]);
    unsafe { run(entity, input.as_ptr(), player, player, value, 0) };
}

// A document's camera, or one that belongs to a computer, a safe or a crane.
pub(super) unsafe fn is_private(camera: Ptr) -> bool {
    unsafe { reader(camera) }.is_some()
}

// The player who reads through this camera, or uses the thing it shows.
unsafe fn reader(camera: Ptr) -> Option<Ptr> {
    if !session::coop_active() {
        return None;
    }
    let handle = unsafe { player::handle(camera) };
    player::slots()
        .find(|&slot| camera_of(slot) == handle)
        .and_then(|slot| unsafe { player::in_slot(slot) })
        .or_else(|| unsafe { cameras::owner(camera) })
}

unsafe extern "thiscall" fn input(
    this: Ptr,
    name: Text,
    activator: Ptr,
    caller: Ptr,
    mut value: Variant,
    output: i32,
) -> bool {
    if session::coop_active()
        && (!unsafe { cameras::claim(this, name, activator) }
            || cameras::is_enable(name) && unsafe { story::camera_too_early(this) })
    {
        return true;
    }
    let original: Input = unsafe { std::mem::transmute(INPUT_ORIGINAL.load(Ordering::Acquire)) };
    let Some(player) = (unsafe { reader(this) }) else {
        return unsafe { original(this, name, activator, caller, value, output) };
    };
    let climb = unsafe { climb::is_climb(this) };
    let slot = unsafe { player::slot_of_entity(player) };
    if climb && value.0[4] == STRING {
        value.0[0] = unsafe { climb::translate(value.0[0] as Text, slot) } as u32;
    }
    let done = acting_for(player, || unsafe {
        original(this, name, activator, caller, value, output)
    });
    if climb && cameras::is_enable(name) {
        unsafe { climb::begun(this, slot) };
    }
    done
}

unsafe extern "thiscall" fn think(this: Ptr) {
    let original: Plain = unsafe { std::mem::transmute(THINK_ORIGINAL.load(Ordering::Acquire)) };
    match unsafe { reader(this) } {
        Some(player) => acting_for(player, || unsafe { original(this) }),
        None => unsafe { original(this) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acting_ends_with_the_call_and_nests() {
        let (a, b) = (0x10 as Ptr, 0x20 as Ptr);
        acting_for(a, || {
            assert_eq!(unsafe { local_player() }, a);
            acting_for(b, || assert_eq!(unsafe { local_player() }, b));
            assert_eq!(unsafe { local_player() }, a);
        });
        assert_eq!(ACTING.load(Ordering::Acquire), 0);
    }
}
