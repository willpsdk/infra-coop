//! Story cameras for several. INFRA's camera takes over "the local player", which on
//! a server is always the host. A cutscene has to be seen by all players, while
//! a computer, a safe or a crane should only take over whoever uses it.

use super::player::{self, HOST, PLAYERS};
use super::{reading, ride, team};
use crate::{Ptr, Text, command::method, console::log, session};
use std::ffi::CStr;
use std::sync::Mutex;

// server.dll 6905.
const ENABLE: usize = 0x002A_8080;
const DISABLE: usize = 0x002A_6E90;
const SET_VIEW: usize = 0x001B_BC10;
const SET_FOV: usize = 0x000D_A200;
const GET_FOV: usize = 0x001B_97D0;
const FLAGS_REMOVE: usize = 0x000C_B520;
const ADD_EFFECTS: usize = 0x000C_B6B0;
// Takes EF_NODRAW away again.
const SHOW: usize = 0x000D_FB80;
const EFFECTS: usize = 0xA8;
const EF_NODRAW: i32 = 0x20;
// CBasePlayer::GetVehicle
const VEHICLE: usize = 0x508 / 4;
const CAMERA_METHODS: usize = 0x005C_3584;
// CBasePlayer::m_hViewEntity
const VIEW: usize = 0xF3C;
// CINFRAViewControl: what it remembers of its player, then its settings.
const STATE: usize = 0x378;
const FROM_PLAYER: usize = 6;
const TO_END: usize = 15;
const HIDDEN_HUD: usize = 0x8EC;
const DRAW_VIEWMODEL: usize = 0x93C;
// FL_FROZEN and FL_ATCONTROLS
const HELD_STILL: i32 = 0x60;
// CBaseEntity::m_iHammerID, which only what comes from the map has.
const HAMMER_ID: usize = 0x204;
const NONE: u32 = u32::MAX;

type State = [u8; 16];
type Plain = unsafe extern "thiscall" fn(Ptr);
type SetView = unsafe extern "thiscall" fn(Ptr, Ptr, bool);
type SetFov = unsafe extern "thiscall" fn(Ptr, Ptr, f32, f32, i32, bool);
type GetFov = unsafe extern "thiscall" fn(Ptr) -> f32;
type SetInt = unsafe extern "thiscall" fn(Ptr, i32);

// Cameras that belong to a thing one person uses. The rest are cutscenes.
const PERSONAL: &[&str] = &[
    "computer_viewcontrol",
    "safe_viewcontrol",
    "intro_enter_viewcontrol",
    "intro_leave_viewcontrol",
    "cranepuzzle_forklift_diesel_vc",
    "phone_viewcontroller",
];

#[derive(Clone, Copy)]
struct Watching {
    camera: u32,
    // The guest's own part of the camera's state, which has room for one player.
    own: [u8; FROM_PLAYER],
}

static OWNERS: Mutex<[u32; PLAYERS]> = Mutex::new([NONE; PLAYERS]);
static WATCHING: Mutex<[Option<Watching>; PLAYERS]> = Mutex::new([None; PLAYERS]);
// Players whose bodies are out of sight for a cutscene.
static UNSEEN: Mutex<[bool; PLAYERS]> = Mutex::new([false; PLAYERS]);

pub(crate) fn begin() {
    if let Ok(mut owners) = OWNERS.lock() {
        *owners = [NONE; PLAYERS];
    }
    if let Ok(mut watching) = WATCHING.lock() {
        *watching = [None; PLAYERS];
    }
    if let Ok(mut unseen) = UNSEEN.lock() {
        *unseen = [false; PLAYERS];
    }
}

fn set_watching(slot: usize, now: Option<Watching>) {
    if let Ok(mut watching) = WATCHING.lock() {
        watching[slot - 1] = now;
    }
}

fn is_personal(name: &CStr) -> bool {
    let name = name.to_bytes();
    PERSONAL.iter().any(|start| {
        name.get(..start.len())
            .is_some_and(|n| n.eq_ignore_ascii_case(start.as_bytes()))
    })
}

// The game makes a camera of its own for a document, a climb or the boat. That
// is always for one player, a cutscene comes from the map.
unsafe fn made_by_game(camera: Ptr) -> bool {
    unsafe { *camera.byte_add(HAMMER_ID).cast::<i32>() == 0 }
}

pub(super) unsafe fn view(player: Ptr) -> u32 {
    unsafe { *player.byte_add(VIEW).cast::<u32>() }
}

pub(super) unsafe fn show_again(slot: usize) {
    let (Some(base), Some(player)) = (player::server(), unsafe { player::connected(slot) }) else {
        return;
    };
    let Some(camera) = (unsafe { player::from_handle(view(player)) }) else {
        return;
    };
    if camera == player {
        return;
    }
    unsafe {
        let set: SetView = std::mem::transmute(base + SET_VIEW);
        set(player, camera, *player.byte_add(VIEW + 4).cast::<bool>());
    }
    log(&format!("camera: player {slot} sees through theirs again"));
}

// Nothing has taken over what they see.
pub(super) unsafe fn own_eyes(player: Ptr) -> bool {
    unsafe { player::from_handle(view(player)) }.is_none_or(|camera| camera == player)
}

// Whose personal camera this is.
pub(super) unsafe fn owner(camera: Ptr) -> Option<Ptr> {
    let handle = unsafe { player::handle(camera) };
    let known = OWNERS.lock().ok()?.iter().position(|&own| own == handle);
    if let Some(slot) = known {
        return unsafe { player::connected(slot + 1) };
    }
    // One that a saved game brought back is whose view it is.
    unsafe { player::everyone() }
        .filter(|_| unsafe { made_by_game(camera) })
        .map(|(_, player)| player)
        .find(|&player| unsafe { view(player) } == handle)
}

pub(super) unsafe fn own(camera: Ptr, slot: usize) {
    let handle = unsafe { player::handle(camera) };
    if let Ok(mut owners) = OWNERS.lock() {
        take(&mut owners, slot, handle);
    }
}

// The others may be busy with cameras of their own, which stay theirs.
fn take(owners: &mut [u32; PLAYERS], slot: usize, handle: u32) {
    for (who, own) in owners.iter_mut().enumerate() {
        if who + 1 == slot {
            *own = handle;
        } else if *own == handle {
            *own = NONE;
        }
    }
}

pub(super) unsafe fn enable(camera: Ptr) {
    let Some(base) = player::server() else { return };
    let enable: Plain = unsafe { std::mem::transmute(base + ENABLE) };
    unsafe { enable(camera) };
}

pub(super) fn is_enable(input: Text) -> bool {
    !input.is_null()
        && unsafe { CStr::from_ptr(input) }
            .to_bytes()
            .eq_ignore_ascii_case(b"Enable")
}

// A computer first sets up the way to its screen and back, which begins at the
// eyes of whoever it belongs to by then.
fn is_beginning(input: Text) -> bool {
    !input.is_null()
        && [&b"Enable"[..], b"SetTargetNode", b"EnableCursor"]
            .iter()
            .any(|name| {
                unsafe { CStr::from_ptr(input) }
                    .to_bytes()
                    .eq_ignore_ascii_case(name)
            })
}

// Someone begins to use a camera. False if someone else is looking through it.
pub(super) unsafe fn claim(camera: Ptr, input: Text, activator: Ptr) -> bool {
    if !is_beginning(input)
        || !is_personal(unsafe { player::name(camera) }) && !unsafe { made_by_game(camera) }
    {
        return true;
    }
    let mut slot = unsafe { player::slot_of_entity(activator) };
    if slot == 0 {
        // A fuel can sets one off. Whoever is closest to it is pouring.
        if !is_personal(unsafe { player::name(camera) }) || unsafe { owner(camera) }.is_some() {
            return true;
        }
        let thing = if activator.is_null() {
            camera
        } else {
            activator
        };
        let Some(near) = (unsafe { nearest(thing) }) else {
            return true;
        };
        slot = near;
    }
    let handle = unsafe { player::handle(camera) };
    if unsafe { player::others(slot) }.any(|(_, other)| unsafe { view(other) } == handle) {
        return false;
    }
    unsafe { own(camera, slot) };
    true
}

unsafe fn nearest(thing: Ptr) -> Option<usize> {
    let at = unsafe { player::origin(thing) };
    unsafe { player::everyone() }
        .filter(|&(_, player)| unsafe { player::alive(player) })
        .map(|(slot, player)| {
            (
                slot,
                team::distance(&unsafe { player::origin(player) }, &at),
            )
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(slot, _)| slot)
}

unsafe fn state(camera: Ptr) -> *mut State {
    unsafe { camera.byte_add(STATE).cast() }
}

fn own_part(state: &State) -> [u8; FROM_PLAYER] {
    let mut own = [0; FROM_PLAYER];
    own.copy_from_slice(&state[..FROM_PLAYER]);
    own
}

// The cutscene the host is in.
unsafe fn cutscene(base: usize, host: Ptr) -> Option<Ptr> {
    let camera = unsafe { player::from_handle(view(host)) }?;
    let ours = unsafe { *camera.cast::<usize>() } == base + CAMERA_METHODS;
    let shared = ours && !unsafe { made_by_game(camera) || reading::is_private(camera) };
    shared.then_some(camera)
}

// The guest looks through the camera as well. It keeps running for the host.
unsafe fn join(base: usize, slot: usize, guest: Ptr, camera: Ptr, before: Option<Watching>) {
    let enable: Plain = unsafe { std::mem::transmute(base + ENABLE) };
    let state = unsafe { state(camera) };
    let hosts = unsafe { *state };
    // It has already moved to its start.
    unsafe { (*state)[FROM_PLAYER] = 0 };
    let last = unsafe { view(guest) };
    reading::acting_for(guest, || unsafe { enable(camera) });
    let own = match before {
        Some(before) if before.camera == last => before.own,
        _ => own_part(unsafe { &*state }),
    };
    unsafe { *state = hosts };
    let camera = unsafe { player::handle(camera) };
    set_watching(slot, Some(Watching { camera, own }));
    log(&format!("camera: player {slot} watches along"));
}

unsafe fn leave(base: usize, host: Ptr, slot: usize, guest: Ptr, watching: Watching) {
    set_watching(slot, None);
    let camera = unsafe { player::from_handle(watching.camera) };
    if let Some(camera) = camera
        && unsafe { view(guest) } == watching.camera
    {
        let disable: Plain = unsafe { std::mem::transmute(base + DISABLE) };
        let state = unsafe { state(camera) };
        let hosts = unsafe { *state };
        unsafe { (&mut *state)[..FROM_PLAYER].copy_from_slice(&watching.own) };
        reading::acting_for(guest, || unsafe { disable(camera) });
        unsafe { *state = hosts };
        // The door behind the host may have closed by now.
        if hosts[TO_END] != 0 {
            unsafe { team::stand_beside(guest, host) };
        }
    }
    log(&format!("camera: player {slot} is back"));
}

// Someone's camera was removed without being switched off. Their view goes back
// to nothing, which means their own eyes. The player themselves must never be
// their own view: the game then asks for their angles without end and crashes.
unsafe fn free(base: usize, player: Ptr) {
    let view = unsafe { view(player) };
    if view == NONE
        || unsafe { player::from_handle(view) }.is_some()
        || !unsafe { player::alive(player) }
    {
        return;
    }
    unsafe {
        let set: SetView = std::mem::transmute(base + SET_VIEW);
        set(player, std::ptr::null_mut(), true);
        let clear: SetInt = std::mem::transmute(base + FLAGS_REMOVE);
        clear(player, HELD_STILL);
        *player.byte_add(HIDDEN_HUD).cast::<u32>() &= !4;
        *player.byte_add(DRAW_VIEWMODEL).cast::<bool>() = true;
    }
    log("camera: gone, its player is back");
}

pub(super) unsafe fn in_vehicle(player: Ptr) -> bool {
    type Vehicle = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    let vehicle: Vehicle = unsafe { std::mem::transmute(method(player, VEHICLE)) };
    !unsafe { vehicle(player) }.is_null()
}

// A cutscene was made without a body in view. Theirs would stand in the picture.
unsafe fn hide_bodies(base: usize, players: &[(usize, Ptr)], hide: bool) {
    let Ok(mut unseen) = UNSEEN.lock() else {
        return;
    };
    for &(slot, player) in players {
        let unseen = &mut unseen[slot - 1];
        let effects = unsafe { player.byte_add(EFFECTS).cast::<i32>() };
        if hide && unsafe { *effects } & EF_NODRAW == 0 {
            let add: SetInt = unsafe { std::mem::transmute(base + ADD_EFFECTS) };
            unsafe { add(player, EF_NODRAW) };
            *unseen = true;
        } else if !hide && std::mem::take(unseen) && !unsafe { in_vehicle(player) } {
            // Leaving a vehicle shows the body again by itself.
            let show: Plain = unsafe { std::mem::transmute(base + SHOW) };
            unsafe { show(player) };
        }
    }
}

// Once a server frame, while the host is not alone.
pub(super) unsafe fn frame(host: Ptr) {
    let Some(base) = player::server() else { return };
    let everyone: Vec<_> = unsafe { player::everyone() }.collect();
    for &(_, player) in &everyone {
        unsafe { free(base, player) };
    }
    let scene = unsafe { cutscene(base, host) };
    unsafe { hide_bodies(base, &everyone, scene.is_some()) };
    for (slot, guest) in everyone.into_iter().filter(|&(slot, _)| slot != HOST) {
        unsafe { watch(base, host, slot, guest, scene) };
    }
}

unsafe fn watch(base: usize, host: Ptr, slot: usize, guest: Ptr, scene: Option<Ptr>) {
    let watching = WATCHING.lock().ok().and_then(|all| all[slot - 1]);
    match (scene, watching) {
        (Some(camera), _) => {
            let handle = unsafe { player::handle(camera) };
            if unsafe { view(guest) } != handle {
                if unsafe { player::alive(guest) } {
                    unsafe { join(base, slot, guest, camera, watching) };
                }
            } else if watching.is_none() {
                // They were in it when the game was saved.
                let own = own_part(unsafe { &*state(camera) });
                let camera = handle;
                set_watching(slot, Some(Watching { camera, own }));
            }
            let get: GetFov = unsafe { std::mem::transmute(base + GET_FOV) };
            let set: SetFov = unsafe { std::mem::transmute(base + SET_FOV) };
            let (theirs, own) = unsafe { (get(host), get(guest)) };
            if (theirs - own).abs() > 0.1 && unsafe { view(guest) } == handle {
                unsafe { set(guest, camera, theirs, 0.0, 0, false) };
            }
        }
        (None, Some(watching)) => unsafe { leave(base, host, slot, guest, watching) },
        (None, None) => {}
    }
}

// Someone's view is taken over, so this is no moment for a checkpoint. A ride can
// last for minutes and is saved along with its riders.
pub(super) unsafe fn running() -> bool {
    session::coop_active()
        && unsafe { player::everyone() }
            .any(|(slot, player)| !unsafe { own_eyes(player) || ride::aboard(slot) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_can_have_a_camera_of_their_own() {
        let mut owners = [NONE; PLAYERS];
        take(&mut owners, 1, 7);
        take(&mut owners, 2, 8);
        assert_eq!(owners, [7, 8, NONE, NONE]);
        take(&mut owners, 2, 7);
        assert_eq!(owners, [NONE, 7, NONE, NONE]);
    }

    #[test]
    fn a_camera_is_claimed_before_its_way_is_set_up() {
        assert!(is_beginning(c"SetTargetNode".as_ptr()));
        assert!(is_beginning(c"enable".as_ptr()));
        assert!(!is_beginning(c"Reverse".as_ptr()));
        assert!(!is_beginning(c"Disable".as_ptr()));
        assert!(!is_beginning(std::ptr::null()));
    }

    #[test]
    fn computers_are_personal_and_cutscenes_are_not() {
        assert!(is_personal(c"computer_viewcontrol"));
        assert!(is_personal(c"Computer_ViewControl_2"));
        assert!(!is_personal(c"start_viewcontrol"));
        assert!(!is_personal(c"company_car_enter"));
        assert!(!is_personal(c""));
    }
}
