use super::{Edit, player};
use crate::{Ptr, Text, session};
use std::ffi::CStr;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

const PLAY_INPUT: usize = 0x0009_3D10;
const EMIT_AMBIENT: usize = 0x0020_EDF0;
const EMIT_NAMED: usize = 0x0020_EFB0;
const EMIT: usize = 0x0020_E880;
const EMITTER: usize = 0x006C_D6F0;
const FILTER: usize = 0x001E_BB80;
const FILTER_END: usize = 0x001E_BBB0;
const FILTER_ALL: usize = 0x001E_C030;
const FILTER_REMOVE: usize = 0x001E_B900;

const STATIC_CHANNEL: i32 = 6;
const ORDINARY: i32 = 70;
const EARSHOT: f32 = 600.0;

static PLAY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static AMBIENT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static NAMED_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ACTIVATOR: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(null_mut());

const BY_HAND: &[&str] = &[
    "items/coins",
    "items/batterypack",
    "object/",
    "door/door_unlock",
    "door/door_locked",
    "door/door_open",
    "door/door_close",
    "door/door_interior",
    "door/drawer",
    "door/keycardlock",
    "door.unlock",
    "door.hinged",
    "doors/switch",
    "buttons/",
    "switches/",
    "player/takekeys",
    "player/eat",
    "player/foley",
    "car/car_door",
    "car/car_key",
    "special/beer_bottle",
    "special/bolt_cutted",
];
const ON_THE_PLAYER: &[&str] = &[
    "items/coins",
    "object/",
    "door/door_unlock",
    "player/takekeys",
    "player/eat",
    "player/foley/15",
    "special/beer_bottle",
];

type Input = unsafe extern "thiscall" fn(Ptr, *mut Ptr);
type Ambient =
    unsafe extern "C" fn(i32, *const player::Vector, Text, f32, i32, i32, i32, f32, *mut f32);
type Named = unsafe extern "thiscall" fn(Ptr, Text, f32, *mut f32);
type Emit = unsafe extern "thiscall" fn(Ptr, Ptr, i32, *mut Sound) -> i32;
type OnFilter = unsafe extern "thiscall" fn(Ptr);
type Remove = unsafe extern "thiscall" fn(Ptr, Ptr);

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x0067_EB60,
        PLAY_INPUT,
        || play_input as *const () as usize,
        &PLAY_ORIGINAL,
    ),
    Edit::call(
        0x0009_474B,
        EMIT_AMBIENT,
        || ambient as *const () as usize,
        &AMBIENT_ORIGINAL,
    ),
    Edit::call(
        0x000A_524D,
        EMIT_NAMED,
        || batteries as *const () as usize,
        &NAMED_ORIGINAL,
    ),
];

#[repr(C)]
struct Sound {
    channel: i32,
    name: Text,
    volume: f32,
    level: i32,
    flags: i32,
    pitch: i32,
    origin: *const player::Vector,
    time: f32,
    duration: *mut f32,
    captions: [u8; 4],
    speaker: i32,
    origins: [u32; 5],
    script: i32,
    layer: i32,
}

fn is_one_of(sound: &[u8], sounds: &[&str]) -> bool {
    let sound = String::from_utf8_lossy(sound)
        .to_ascii_lowercase()
        .replace('\\', "/");
    let sound = sound.trim_start_matches(['$', ')', '*', '#', '^', '@', '<', '>']);
    sounds.iter().any(|start| sound.starts_with(start))
}

fn in_earshot(from: player::Vector, to: player::Vector) -> bool {
    let apart: f32 = (0..3).map(|i| (from[i] - to[i]).powi(2)).sum();
    apart <= EARSHOT * EARSHOT
}

unsafe fn emit(base: usize, entity: i32, at: player::Vector, sound: &mut Sound) {
    let on_filter = |rva: usize| -> OnFilter { unsafe { std::mem::transmute(base + rva) } };
    let remove: Remove = unsafe { std::mem::transmute(base + FILTER_REMOVE) };
    let emit: Emit = unsafe { std::mem::transmute(base + EMIT) };
    let mut filter = [0_u32; 8];
    let filter: Ptr = filter.as_mut_ptr().cast();
    unsafe {
        on_filter(FILTER)(filter);
        on_filter(FILTER_ALL)(filter);
        for (_, player) in player::everyone() {
            if !in_earshot(at, player::origin(player)) {
                remove(filter, player);
            }
        }
        emit((base + EMITTER) as Ptr, filter, entity, sound);
        on_filter(FILTER_END)(filter);
    }
}

unsafe extern "thiscall" fn play_input(this: Ptr, data: *mut Ptr) {
    let original: Input = unsafe { std::mem::transmute(PLAY_ORIGINAL.load(Ordering::Acquire)) };
    ACTIVATOR.store(unsafe { *data }, Ordering::Release);
    unsafe { original(this, data) };
    ACTIVATOR.store(null_mut(), Ordering::Release);
}

unsafe extern "C" fn ambient(
    entity: i32,
    origin: *const player::Vector,
    name: Text,
    volume: f32,
    level: i32,
    flags: i32,
    pitch: i32,
    delay: f32,
    duration: *mut f32,
) {
    let original: Ambient =
        unsafe { std::mem::transmute(AMBIENT_ORIGINAL.load(Ordering::Acquire)) };
    let stock = || unsafe {
        original(
            entity, origin, name, volume, level, flags, pitch, delay, duration,
        )
    };
    if flags != 0 || name.is_null() || !session::coop_active() {
        return stock();
    }
    let Some(base) = player::server() else {
        return stock();
    };
    let sound = unsafe { CStr::from_ptr(name) }.to_bytes();
    let (at, level) = if level > 0 {
        if !is_one_of(sound, BY_HAND) {
            return stock();
        }
        (unsafe { *origin }, level)
    } else {
        let who = ACTIVATOR.load(Ordering::Acquire);
        if !is_one_of(sound, ON_THE_PLAYER) || who.is_null() || !unsafe { player::is_player(who) } {
            return stock();
        }
        (unsafe { player::origin(who) }, ORDINARY)
    };
    let mut sound = Sound {
        channel: STATIC_CHANNEL,
        name,
        volume,
        level,
        flags,
        pitch,
        origin: &raw const at,
        time: 0.0,
        duration,
        captions: [1, 0, 0, 0],
        speaker: -1,
        origins: [0; 5],
        script: -1,
        layer: 1,
    };
    unsafe { emit(base, entity, at, &mut sound) };
}

unsafe extern "thiscall" fn batteries(this: Ptr, name: Text, time: f32, duration: *mut f32) {
    let slot = unsafe { player::slot_of_entity(this) };
    let (Some(base), true, true) = (player::server(), slot != 0, session::coop_active()) else {
        let original: Named =
            unsafe { std::mem::transmute(NAMED_ORIGINAL.load(Ordering::Acquire)) };
        return unsafe { original(this, name, time, duration) };
    };
    let mut sound = Sound {
        channel: 0,
        name,
        volume: 1.0,
        level: 0,
        flags: 0,
        pitch: 100,
        origin: std::ptr::null(),
        time,
        duration,
        captions: [1, 0, 1, 0],
        speaker: -1,
        origins: [0; 5],
        script: -1,
        layer: 1,
    };
    unsafe { emit(base, slot as i32, player::origin(this), &mut sound) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_hands_do_is_heard_nearby() {
        for sound in [
            "door/door_unlock_keys_001.wav",
            "Door.UnlockKeys.001",
            "door\\keycardlock_open.wav",
            "$player/takekeys_001.wav",
            "items/coins_001.wav",
            "buttons/button_003.wav",
        ] {
            assert!(is_one_of(sound.as_bytes(), BY_HAND), "{sound}");
        }
    }

    #[test]
    fn the_story_is_heard_by_all() {
        for sound in [
            "ambient/random/abstract_023.wav",
            "items/phone/vibrate_soft_loop_001.wav",
            "door/floodgate_001.wav",
            "door/rollingdoor_move_001_loop.wav",
            "special/coffee_effect_001.wav",
            "voice/player/sewer3_intro_1.wav",
            "",
        ] {
            assert!(!is_one_of(sound.as_bytes(), BY_HAND), "{sound}");
        }
        assert!(!is_one_of(b"door/door_close_017.wav", ON_THE_PLAYER));
        assert!(!is_one_of(b"buttons/lever_005.wav", ON_THE_PLAYER));
    }

    #[test]
    fn earshot_ends() {
        assert!(in_earshot([0.0; 3], [300.0, 400.0, 0.0]));
        assert!(!in_earshot([0.0; 3], [0.0, 500.0, 500.0]));
    }

    #[test]
    fn a_sound_is_laid_out_as_the_game_has_it() {
        assert_eq!(std::mem::offset_of!(Sound, origin), 0x18);
        assert_eq!(std::mem::offset_of!(Sound, duration), 0x20);
        assert_eq!(std::mem::offset_of!(Sound, speaker), 0x28);
        assert_eq!(std::mem::offset_of!(Sound, script), 0x40);
        assert_eq!(size_of::<Sound>(), 0x48);
    }
}
