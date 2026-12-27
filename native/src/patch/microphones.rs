use super::player::{self, Vector};
use super::{Edit, calls};
use crate::{Ptr, Text, session};
use std::ptr::null;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const AROUND: usize = 0x0001_A340;
const EMIT: usize = 0x0020_ED40;
const SOUND_PLAYED: usize = 0x0012_08B0;
const CAN_HEAR: usize = 0x0011_FE60;
const FILTER_ALL: usize = 0x001E_C030;
const INDEX: usize = 0x000D_6B40;
const MICROPHONES: usize = 0x0078_78D8;
const MICROPHONE_COUNT: usize = 0x0078_78E4;
const MEASURED_FROM: usize = 0x364;

static AROUND_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static EMIT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static PLAYED_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SPOKEN: AtomicBool = AtomicBool::new(false);
static EMITTING: AtomicBool = AtomicBool::new(false);
static REPEATED: AtomicBool = AtomicBool::new(false);
static HEARD: Mutex<Vec<(usize, i32)>> = Mutex::new(Vec::new());

type Around = unsafe extern "thiscall" fn(Ptr, Ptr, i32) -> Ptr;
type Emit = unsafe extern "C" fn(Ptr, i32, Ptr) -> i32;
type Played =
    unsafe extern "thiscall" fn(Ptr, i32, Text, i32, f32, i32, i32, *const Vector, f32, Ptr) -> i32;
type CanHear = unsafe extern "thiscall" fn(Ptr, i32, i32, *mut f32, *const Vector) -> bool;
type OnFilter = unsafe extern "thiscall" fn(Ptr);
type Index = unsafe extern "thiscall" fn(Ptr) -> i32;

pub(super) const EDITS: &[Edit] = &[
    Edit::call(
        0x001F_E7B4,
        AROUND,
        || around as *const () as usize,
        &AROUND_ORIGINAL,
    ),
    Edit::call(
        0x001F_EB85,
        EMIT,
        || emit as *const () as usize,
        &EMIT_ORIGINAL,
    ),
    Edit::call(
        0x0012_0BD1,
        SOUND_PLAYED,
        || played as *const () as usize,
        &PLAYED_ORIGINAL,
    ),
];

unsafe fn on_microphone(base: usize, actor: Ptr, level: i32) -> bool {
    let can_hear: CanHear = unsafe { std::mem::transmute(base + CAN_HEAR) };
    let index: Index = unsafe { std::mem::transmute(base + INDEX) };
    let (handles, count) = unsafe {
        (
            *((base + MICROPHONES) as *const *const u32),
            *((base + MICROPHONE_COUNT) as *const i32),
        )
    };
    if handles.is_null() || count <= 0 {
        return false;
    }
    let actor = unsafe { index(actor) };
    (0..count as usize)
        .filter_map(|i| unsafe { player::from_handle(*handles.add(i)) })
        .filter(|mic| unsafe {
            player::from_handle(*mic.byte_add(MEASURED_FROM).cast::<u32>()).is_some()
        })
        .any(|mic| {
            let mut volume = 1.0;
            unsafe { can_hear(mic, actor, level, &raw mut volume, null()) }
        })
}

unsafe extern "thiscall" fn around(filter: Ptr, actor: Ptr, level: i32) -> Ptr {
    let original: Around = unsafe { std::mem::transmute(AROUND_ORIGINAL.load(Ordering::Acquire)) };
    let made = unsafe { original(filter, actor, level) };
    SPOKEN.store(false, Ordering::Release);
    if let Ok(mut heard) = HEARD.lock() {
        heard.clear();
    }
    if let Some(base) = player::server()
        && session::coop_active()
        && !calls::is_for_one()
        && unsafe { on_microphone(base, actor, level) }
    {
        let everyone: OnFilter = unsafe { std::mem::transmute(base + FILTER_ALL) };
        unsafe { everyone(filter) };
    }
    made
}

unsafe extern "C" fn emit(filter: Ptr, entity: i32, sound: Ptr) -> i32 {
    let original: Emit = unsafe { std::mem::transmute(EMIT_ORIGINAL.load(Ordering::Acquire)) };
    let repeated = SPOKEN.swap(true, Ordering::AcqRel) && session::coop_active();
    REPEATED.store(repeated, Ordering::Release);
    EMITTING.store(true, Ordering::Release);
    let emitted = unsafe { original(filter, entity, sound) };
    EMITTING.store(false, Ordering::Release);
    REPEATED.store(false, Ordering::Release);
    emitted
}

fn already(heard: &[(usize, i32)], microphone: usize) -> Option<i32> {
    heard
        .iter()
        .rev()
        .find(|(mic, _)| *mic == microphone)
        .map(|(_, result)| *result)
}

unsafe extern "thiscall" fn played(
    this: Ptr,
    entity: i32,
    name: Text,
    level: i32,
    volume: f32,
    flags: i32,
    pitch: i32,
    origin: *const Vector,
    time: f32,
    origins: Ptr,
) -> i32 {
    if REPEATED.load(Ordering::Acquire)
        && let Some(result) = HEARD
            .lock()
            .ok()
            .and_then(|heard| already(&heard, this as usize))
    {
        return result;
    }
    let original: Played = unsafe { std::mem::transmute(PLAYED_ORIGINAL.load(Ordering::Acquire)) };
    let result = unsafe {
        original(
            this, entity, name, level, volume, flags, pitch, origin, time, origins,
        )
    };
    if EMITTING.load(Ordering::Acquire)
        && let Ok(mut heard) = HEARD.lock()
    {
        heard.push((this as usize, result));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_microphone_relays_a_line_once() {
        assert_eq!(already(&[], 8), None);
        assert_eq!(already(&[(8, 0), (8, 1)], 8), Some(1));
        assert_eq!(already(&[(8, 1)], 4), None);
    }
}
