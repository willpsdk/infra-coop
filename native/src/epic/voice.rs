//! Epic's own voice chat. The lobby of a room has a voice room as well, which
//! takes what this player says and gives back what each of the others says. It
//! plays nothing itself, for where a voice comes from is not known there.
//!
//! The project at Epic has to allow it. Until then rooms are made without it,
//! and voices go through the game's own connection instead.

use super::api::*;
use super::{describe, handles, me, remember, with};
use crate::online::SteamId;
use crate::{CStr, Ptr, Text, console::log};
use std::ffi::CString;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
// Epic takes a voice in pieces of exactly ten milliseconds.
const PIECE: usize = 480;
// More than this means that nobody listens.
const BACKLOG: usize = 400;
const CHECK: Duration = Duration::from_millis(500);

struct Room {
    who: (CString, usize),
    name: CString,
    notification: u64,
    // Whether its connection stands, and when that was looked at.
    on: bool,
    checked: Option<Instant>,
    // What is still too short to be sent.
    rest: Vec<i16>,
}

static ROOM: Mutex<Option<Room>> = Mutex::new(None);
// Filled by a thread of the library.
static HEARD: Mutex<Vec<(usize, Vec<f32>)>> = Mutex::new(Vec::new());
static REFUSED: AtomicBool = AtomicBool::new(false);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}

// The library brings no sound system of its own for Windows.
pub(super) fn sound_library() -> Option<CString> {
    let windows = PathBuf::from(std::env::var_os("SystemRoot")?);
    let file = ["SysWOW64", "System32"]
        .map(|folder| windows.join(folder).join("XAudio2_9.dll"))
        .into_iter()
        .find(|file| file.is_file())?;
    CString::new(file.to_str()?).ok()
}

// Neither records nor plays anything by itself.
pub(super) fn by_hand() -> LocalVoice {
    LocalVoice {
        version: 1,
        flags: 0,
        manual_input: 1,
        manual_output: 1,
        starts_muted: 0,
        reserved: null_mut(),
    }
}

// Whether it is worth trying to get a voice room.
pub(super) fn possible() -> bool {
    !REFUSED.load(Ordering::Acquire) && sound_library().is_some()
}

pub(super) fn refused(code: Code) {
    if !REFUSED.swap(true, Ordering::AcqRel) {
        log(&format!(
            "epic: no voice room ({}), voices go through the game instead",
            describe(code)
        ));
    }
}

// What the players hear is made from the voice as it is, so Epic must not work on
// it. That counts only for rooms that are entered afterwards.
pub(super) fn leave_voices_alone() {
    let Some(h) = handles() else { return };
    for setting in [
        c"DisableEchoCancelation",
        c"DisableNoiseSupression",
        c"DisableAutoGainControl",
        c"DisableDtx",
    ] {
        let options = Two {
            version: 1,
            first: setting.as_ptr(),
            second: c"True".as_ptr(),
        };
        let code = unsafe { (h.api.voice_setting)(h.voice as Ptr, &raw const options) };
        if code != SUCCESS {
            let setting = setting.to_string_lossy();
            log(&format!("epic: {setting} did not work, {}", describe(code)));
        }
    }
}

// This player is in a lobby now, which may have a voice room.
pub(super) fn enter(lobby: &CStr) {
    leave();
    let (Some(h), Some(me)) = (handles(), me()) else {
        return;
    };
    let which = Two {
        version: 1,
        first: lobby.as_ptr(),
        second: me,
    };
    let mut name = [0; 512];
    let mut size = name.len() as u32;
    let code = unsafe {
        (h.api.voice_room)(
            h.lobby as Ptr,
            &raw const which,
            name.as_mut_ptr(),
            &raw mut size,
        )
    };
    if code != SUCCESS {
        return;
    }
    let name = unsafe { CStr::from_ptr(name.as_ptr()) }.to_owned();
    let options = BeforeRender {
        version: 1,
        me,
        room: name.as_ptr(),
        unmixed: 1,
    };
    let notification =
        unsafe { (h.api.on_voice)(h.audio as Ptr, &raw const options, null_mut(), heard) };
    *lock(&ROOM) = Some(Room {
        who: (lobby.to_owned(), me as usize),
        name,
        notification,
        on: false,
        checked: None,
        rest: Vec::new(),
    });
}

pub(super) fn leave() {
    let room = lock(&ROOM).take();
    if let (Some(room), Some(h)) = (room, handles()) {
        let [low, high] = [room.notification as u32, (room.notification >> 32) as u32];
        unsafe { (h.api.off_voice)(h.audio as Ptr, low, high) };
    }
    lock(&HEARD).clear();
}

unsafe extern "system" fn heard(what: *const Heard) {
    let what = unsafe { &*what };
    if what.buffer.is_null() || what.from.is_null() {
        return;
    }
    let buffer = unsafe { &*what.buffer };
    if buffer.samples.is_null() || buffer.rate != RATE || !(1..=8).contains(&buffer.channels) {
        return;
    }
    let channels = buffer.channels as usize;
    let length = (buffer.count as usize).min(RATE as usize) * channels;
    let samples = unsafe { std::slice::from_raw_parts(buffer.samples, length) };
    let samples = samples.iter().step_by(channels);
    let samples = samples.map(|&x| f32::from(x) / 32_768.0).collect();
    let mut waiting = lock(&HEARD);
    if waiting.len() < BACKLOG {
        waiting.push((what.from as usize, samples));
    }
}

// Whether this player can hear and be heard through it at the moment.
pub(crate) fn ready() -> bool {
    let mut room = lock(&ROOM);
    let (Some(room), Some(h)) = (room.as_mut(), handles()) else {
        return false;
    };
    if room.checked.is_none_or(|at| at.elapsed() > CHECK) {
        room.checked = Some(Instant::now());
        let which = Two {
            version: 1,
            first: room.who.0.as_ptr(),
            second: room.who.1 as User,
        };
        let mut on = 0;
        let code = unsafe { (h.api.voice_on)(h.lobby as Ptr, &raw const which, &raw mut on) };
        room.on = code == SUCCESS && on != 0;
    }
    room.on
}

// What this player says.
pub(crate) fn say(samples: &[f32]) {
    let mut room = lock(&ROOM);
    let (Some(room), Some(h)) = (room.as_mut(), handles()) else {
        return;
    };
    let whole = samples
        .iter()
        .map(|x| (x.clamp(-1.0, 1.0) * 32_767.0) as i16);
    room.rest.extend(whole);
    let mut left = std::mem::take(&mut room.rest);
    for piece in left.as_chunks_mut::<PIECE>().0 {
        let buffer = Buffer {
            version: 1,
            samples: piece.as_mut_ptr(),
            count: PIECE as u32,
            rate: RATE,
            channels: 1,
        };
        let options = SendVoice {
            version: 1,
            me: room.who.1 as User,
            room: room.name.as_ptr(),
            buffer: &raw const buffer,
        };
        unsafe { (h.api.say)(h.audio as Ptr, &raw const options) };
    }
    room.rest = left.split_off(left.len() - left.len() % PIECE);
}

// What the others said since this was last asked for, and who.
pub(crate) fn said() -> Vec<(SteamId, Vec<f32>)> {
    let waiting = std::mem::take(&mut *lock(&HEARD));
    let known = |from: usize| remember(from as User);
    waiting
        .into_iter()
        .filter_map(|(from, samples)| Some((known(from)?, samples)))
        .collect()
}

// How a call for a room is made again, without a voice room.
#[derive(Clone)]
pub(super) struct Attempt {
    pub call: u64,
    pub lobby: CString,
    // Only whoever makes a room says for how many it is.
    pub members: Option<u32>,
}

// The attempt that has just failed, if it was one with a voice room and not
// for a reason that has nothing to do with that.
pub(super) fn again(call: u64, code: Code) -> Option<Attempt> {
    let attempt = with(|state| state.attempt.take_if(|attempt| attempt.call == call));
    let other = [SUCCESS, NOT_FOUND, ALREADY_IN_LOBBY, FULL].contains(&code);
    attempt.flatten().filter(|_| !other)
}

pub(super) fn options(windows: &WindowsVoice) -> VoiceOptions {
    VoiceOptions {
        version: 2,
        windows,
        // The room stays connected when another window is in front.
        in_background: 1,
        reserved: null_mut(),
    }
}

pub(super) fn windows(library: Option<&CString>) -> WindowsVoice {
    let library: Text = library.map_or(null(), |library| library.as_ptr());
    WindowsVoice {
        version: 1,
        library,
    }
}
