//! Climbing and the boat for several. When someone climbs a ledge or gets in or out of
//! the boat, the game moves them with a camera it makes on the spot. It gave that
//! camera to "the local player", which is always the host, and it finds the parts
//! of a climb by name, so two climbs at once got mixed up.

use super::Edit;
use super::player::{self, HOST, PLAYERS, Vector};
use super::{cameras, held, reading, team};
use crate::{Ptr, Text, session};
use std::ffi::CStr;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

// server.dll 6905.
const ENABLE: usize = 0x002A_8080;
const BOAT_ENTRY: usize = 0x0028_BE60;
const BOAT_EXIT: usize = 0x0028_9910;
const SEAT: usize = 0x0028_8D20;
const SET_NAME: usize = 0x0002_C8D0;
// typedescription_t::inputFunc
const INPUT: usize = 0x18;

const CAMERA: &CStr = c"player_climb_viewcontrol";
const END: &CStr = c"player_climb_viewcontrolDestination";
const CAMERAS: [&CStr; PLAYERS] = [
    c"player_climb_viewcontrol_1",
    c"player_climb_viewcontrol_2",
    c"player_climb_viewcontrol_3",
    c"player_climb_viewcontrol_4",
];
const ENDS: [&CStr; PLAYERS] = [
    c"player_climb_viewcontrolDestination_1",
    c"player_climb_viewcontrolDestination_2",
    c"player_climb_viewcontrolDestination_3",
    c"player_climb_viewcontrolDestination_4",
];
const KILL_CAMERA: [&CStr; PLAYERS] = [
    c"OnEndFollow player_climb_viewcontrol_1:Kill:0:0:-1",
    c"OnEndFollow player_climb_viewcontrol_2:Kill:0:0:-1",
    c"OnEndFollow player_climb_viewcontrol_3:Kill:0:0:-1",
    c"OnEndFollow player_climb_viewcontrol_4:Kill:0:0:-1",
];
const KILL_END: [&CStr; PLAYERS] = [
    c"OnEndFollow player_climb_viewcontrolDestination_1:Kill:0:0:-1",
    c"OnEndFollow player_climb_viewcontrolDestination_2:Kill:0:0:-1",
    c"OnEndFollow player_climb_viewcontrolDestination_3:Kill:0:0:-1",
    c"OnEndFollow player_climb_viewcontrolDestination_4:Kill:0:0:-1",
];

type Plain = unsafe extern "thiscall" fn(Ptr);
type Entry = unsafe extern "thiscall" fn(Ptr, Ptr, i32);
type Exit = unsafe extern "thiscall" fn(Ptr, Ptr) -> bool;
type Input = unsafe extern "thiscall" fn(Ptr, *mut Ptr);

static ENTRY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static EXIT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SEAT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ENTRY_CAMERA: AtomicUsize = AtomicUsize::new(0);
static EXIT_CAMERA: AtomicUsize = AtomicUsize::new(0);
// Who is on their way into the boat.
static BOARDING: AtomicU32 = AtomicU32::new(u32::MAX);

pub(super) const EDITS: &[Edit] = &[
    // CINFRABoatServerVehicle
    Edit::hook(
        0x005B_3D38,
        BOAT_ENTRY,
        || boat_entry as *const () as usize,
        &ENTRY_ORIGINAL,
    ),
    Edit::hook(
        0x005B_3D3C,
        BOAT_EXIT,
        || boat_exit as *const () as usize,
        &EXIT_ORIGINAL,
    ),
    Edit::call(
        0x0028_C1B8,
        ENABLE,
        || boat_camera as *const () as usize,
        &ENTRY_CAMERA,
    ),
    Edit::call(
        0x0028_9D41,
        ENABLE,
        || boat_camera as *const () as usize,
        &EXIT_CAMERA,
    ),
    // Its input EnterVehicleForcedImmediate
    Edit::hook(
        0x006E_59E8 + INPUT,
        SEAT,
        || take_seat as *const () as usize,
        &SEAT_ORIGINAL,
    ),
];

pub(super) fn begin() {
    BOARDING.store(u32::MAX, Ordering::Release);
}

unsafe extern "thiscall" fn boat_entry(this: Ptr, passenger: Ptr, custom: i32) {
    let run: Entry = unsafe { std::mem::transmute(ENTRY_ORIGINAL.load(Ordering::Acquire)) };
    if !session::coop_active() || unsafe { player::slot_of_entity(passenger) } == 0 {
        return unsafe { run(this, passenger, custom) };
    }
    BOARDING.store(unsafe { player::handle(passenger) }, Ordering::Release);
    reading::acting_for(passenger, || unsafe { run(this, passenger, custom) });
}

unsafe extern "thiscall" fn boat_exit(this: Ptr, passenger: Ptr) -> bool {
    let run: Exit = unsafe { std::mem::transmute(EXIT_ORIGINAL.load(Ordering::Acquire)) };
    if !session::coop_active() || unsafe { player::slot_of_entity(passenger) } == 0 {
        return unsafe { run(this, passenger) };
    }
    reading::acting_for(passenger, || unsafe { run(this, passenger) })
}

unsafe extern "thiscall" fn boat_camera(camera: Ptr) {
    if session::coop_active()
        && let Some(player) = reading::acting()
    {
        unsafe { cameras::own(camera, player::slot_of_entity(player)) };
    }
    let enable: Plain = unsafe { std::mem::transmute(ENTRY_CAMERA.load(Ordering::Acquire)) };
    unsafe { enable(camera) };
}

// The boat sends this to itself without saying who is meant.
unsafe extern "thiscall" fn take_seat(this: Ptr, data: *mut Ptr) {
    let run: Input = unsafe { std::mem::transmute(SEAT_ORIGINAL.load(Ordering::Acquire)) };
    let boarding = BOARDING.swap(u32::MAX, Ordering::AcqRel);
    if session::coop_active()
        && unsafe { player::slot_of_entity(*data) } == 0
        && let Some(player) = unsafe { player::from_handle(boarding) }
    {
        unsafe { *data = player };
    }
    unsafe { run(this, data) };
}

// What a climb's camera is told, with the names this player's climb goes by.
fn own_words(words: &CStr, slot: usize) -> Option<&'static CStr> {
    let who = slot.checked_sub(HOST)?;
    let (words, camera, end) = (words.to_bytes(), CAMERA.to_bytes(), END.to_bytes());
    let names = |name: &[u8]| {
        words
            .strip_prefix(b"OnEndFollow ")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|rest| rest.starts_with(b":Kill"))
    };
    if words == end {
        ENDS.get(who).copied()
    } else if names(camera) {
        KILL_CAMERA.get(who).copied()
    } else if names(end) {
        KILL_END.get(who).copied()
    } else {
        None
    }
}

pub(super) unsafe fn is_climb(camera: Ptr) -> bool {
    let name = unsafe { player::name(camera) };
    name == CAMERA || CAMERAS.contains(&name)
}

pub(super) unsafe fn translate(words: Text, slot: usize) -> Text {
    if words.is_null() {
        return words;
    }
    own_words(unsafe { CStr::from_ptr(words) }, slot).map_or(words, CStr::as_ptr)
}

unsafe fn rename(base: usize, entity: Ptr, name: &'static CStr) {
    type SetName = unsafe extern "thiscall" fn(Ptr, Text);
    let set: SetName = unsafe { std::mem::transmute(base + SET_NAME) };
    unsafe { set(entity, name.as_ptr()) };
}

// Once the climb has begun. Until then the game looks for it by its own names.
pub(super) unsafe fn begun(camera: Ptr, slot: usize) {
    let (Some(base), Some(who)) = (player::server(), slot.checked_sub(HOST)) else {
        return;
    };
    if who >= CAMERAS.len() || unsafe { player::name(camera) } != CAMERA {
        return;
    }
    let from: Vector = unsafe { player::origin(camera) };
    let end = unsafe { held::entities(base) }
        .into_iter()
        .filter(|&entity| unsafe { player::name(entity) } == END)
        .map(|entity| {
            let far = team::distance(&unsafe { player::origin(entity) }, &from);
            (entity, far)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((end, _)) = end {
        unsafe {
            rename(base, end, ENDS[who]);
            rename(base, camera, CAMERAS[who]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_climb_is_told_about_its_own_parts() {
        let told = |words, slot| own_words(words, slot).map(CStr::to_bytes);
        assert_eq!(told(END, 1), Some(ENDS[0].to_bytes()));
        assert_eq!(told(END, 2), Some(ENDS[1].to_bytes()));
        let camera = c"OnEndFollow player_climb_viewcontrol:Kill:0:0:-1";
        let end = c"OnEndFollow player_climb_viewcontrolDestination:Kill:0:0:-1";
        assert_eq!(told(camera, 2), Some(KILL_CAMERA[1].to_bytes()));
        assert_eq!(told(end, 2), Some(KILL_END[1].to_bytes()));
        assert_eq!(told(ENDS[1], 2), None);
        assert_eq!(told(c"computer_viewcontrol_path_1", 2), None);
        assert_eq!(told(END, 0), None);
    }
}
