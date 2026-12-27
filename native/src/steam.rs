use crate::console::log;
use crate::online::{Call, SteamId};
use crate::{Ptr, Text, command::method, patch::engine_base};
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};

const CONTEXT: usize = 0x0009_6640;
const USER: usize = 0x00;
const FRIENDS: usize = 0x04;
const UTILS: usize = 0x08;
const MATCHMAKING: usize = 0x0C;
const NETWORKING: usize = 0x1C;

const LOBBY_INVISIBLE: i32 = 3;
const DISTANCE_WORLDWIDE: i32 = 3;
const RESULT_OK: i32 = 1;

static STOCK: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
#[derive(Default)]
struct Created {
    result: i32,
    _pad: i32,
    lobby: u64,
}

#[repr(C)]
#[derive(Default)]
struct Entered {
    lobby: u64,
    permissions: u32,
    locked: u32,
    response: u32,
    _pad: u32,
}

const CREATED: i32 = 513;
const ENTERED: i32 = 504;
const FOUND: i32 = 510;

fn slot(offset: usize) -> Option<*mut Ptr> {
    type Context = unsafe extern "C" fn() -> *mut u8;
    let base = engine_base()?;
    let context: Context = unsafe { std::mem::transmute(base + CONTEXT) };
    Some(unsafe { context().add(offset) }.cast())
}

fn interface(offset: usize) -> Option<Ptr> {
    let object = unsafe { *slot(offset)? };
    (!object.is_null()).then_some(object)
}

pub(crate) fn replace_networking(object: Option<Ptr>) {
    let Some(slot) = slot(NETWORKING) else { return };
    match object {
        Some(object) => {
            let stock = unsafe { slot.replace(object) };
            STOCK.store(stock as usize, Ordering::Release);
        }
        None => unsafe { slot.write(STOCK.swap(0, Ordering::AcqRel) as Ptr) },
    }
}

macro_rules! call {
    ($offset:expr, $index:expr, ($($type:ty),*) -> $result:ty, $($arg:expr),*) => {
        interface($offset).map(|object| unsafe {
            type Method = unsafe extern "thiscall" fn(Ptr $(, $type)*) -> $result;
            let run: Method = std::mem::transmute(method(object, $index));
            run(object $(, $arg)*)
        })
    };
}

macro_rules! id {
    ($offset:expr, $index:expr, ($($type:ty),*), $($arg:expr),*) => {{
        let mut id: SteamId = 0;
        call!($offset, $index, (*mut SteamId $(, $type)*) -> Ptr, &raw mut id $(, $arg)*);
        (id != 0).then_some(id)
    }};
}

fn text(text: Option<Text>) -> String {
    match text {
        Some(text) if !text.is_null() => unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned(),
        _ => String::new(),
    }
}

pub(crate) fn available() -> bool {
    interface(MATCHMAKING).is_some() && interface(UTILS).is_some() && me().is_some() && online()
}

fn online() -> bool {
    call!(USER, 1, () -> bool,) == Some(true)
}

pub(crate) fn me() -> Option<SteamId> {
    id!(USER, 2, (),)
}

pub(crate) fn name(who: SteamId) -> String {
    text(call!(FRIENDS, 7, (SteamId) -> Text, who))
}

pub(crate) fn picture(who: SteamId) -> Option<(usize, usize, Vec<u8>)> {
    if call!(FRIENDS, 30, (SteamId, bool) -> bool, who, false)? {
        return None;
    }
    [29, 28].into_iter().find_map(|size| {
        let image = call!(FRIENDS, size, (SteamId) -> i32, who).filter(|&image| image > 0)?;
        let (mut wide, mut high) = (0u32, 0u32);
        call!(UTILS, 5, (i32, *mut u32, *mut u32) -> bool, image, &raw mut wide, &raw mut high)
            .filter(|&known| known && (1..=512).contains(&wide) && (1..=512).contains(&high))?;
        let mut pixels = vec![0u8; 4 * wide as usize * high as usize];
        let length = pixels.len() as i32;
        call!(UTILS, 6, (i32, *mut u8, i32) -> bool, image, pixels.as_mut_ptr(), length)
            .filter(|&known| known)?;
        Some((wide as usize, high as usize, pixels))
    })
}

fn pending(call: Option<u64>) -> Option<Call> {
    call.filter(|&call| call != 0).map(Call)
}

pub(crate) fn create_lobby(members: i32) -> Option<Call> {
    pending(call!(MATCHMAKING, 13, (i32, i32) -> u64, LOBBY_INVISIBLE, members))
}

pub(crate) fn find_lobby(key: &CStr, value: &str) -> Option<Call> {
    let value = CString::new(value).ok()?;
    call!(MATCHMAKING, 5, (Text, Text, i32) -> (), key.as_ptr(), value.as_ptr(), 0)?;
    call!(MATCHMAKING, 9, (i32) -> (), DISTANCE_WORLDWIDE)?;
    pending(call!(MATCHMAKING, 4, () -> u64,))
}

pub(crate) fn join_lobby(lobby: SteamId) -> Option<Call> {
    pending(call!(MATCHMAKING, 14, (SteamId) -> u64, lobby))
}

pub(crate) fn leave_lobby(lobby: SteamId) {
    call!(MATCHMAKING, 15, (SteamId) -> (), lobby);
}

pub(crate) fn found_lobby(index: i32) -> Option<SteamId> {
    id!(MATCHMAKING, 12, (i32), index)
}

pub(crate) fn members(lobby: SteamId) -> Vec<SteamId> {
    let count = call!(MATCHMAKING, 17, (SteamId) -> i32, lobby).unwrap_or(0);
    (0..count)
        .filter_map(|index| id!(MATCHMAKING, 18, (SteamId, i32), lobby, index))
        .collect()
}

pub(crate) fn owner(lobby: SteamId) -> Option<SteamId> {
    id!(MATCHMAKING, 35, (SteamId), lobby)
}

pub(crate) fn data(lobby: SteamId, key: &CStr) -> String {
    text(call!(MATCHMAKING, 19, (SteamId, Text) -> Text, lobby, key.as_ptr()))
}

pub(crate) fn set_data(lobby: SteamId, key: &CStr, value: &str) {
    if let Ok(value) = CString::new(value) {
        call!(MATCHMAKING, 20, (SteamId, Text, Text) -> bool, lobby, key.as_ptr(), value.as_ptr());
    }
}

pub(crate) fn accept_packets(from: SteamId) {
    call!(NETWORKING, 3, (SteamId) -> bool, from);
}

const VOICE_RATE: u32 = 48_000;

pub(crate) enum Voice {
    Packed(Vec<u8>),
    Nothing,
    Refused,
}

pub(crate) fn record_voice(on: bool) {
    let index = if on { 7 } else { 8 };
    call!(USER, index, () -> (),);
}

pub(crate) fn voice() -> Voice {
    let mut data = vec![0u8; 16384];
    let (mut size, mut none) = (0u32, 0u32);
    let code = call!(
        USER, 10, (bool, *mut u8, u32, *mut u32, bool, *mut u8, u32, *mut u32, u32) -> i32,
        true, data.as_mut_ptr(), data.len() as u32, &raw mut size,
        false, std::ptr::null_mut(), 0, &raw mut none, VOICE_RATE
    );
    match code {
        Some(0) if size > 0 => {
            data.truncate(size as usize);
            Voice::Packed(data)
        }
        Some(0 | 3 | 4) => Voice::Nothing,
        _ => Voice::Refused,
    }
}

pub(crate) fn unpack_voice(data: &[u8]) -> Option<Vec<f32>> {
    let mut samples = vec![0i16; VOICE_RATE as usize];
    let mut size = 0u32;
    let code = call!(
        USER, 11, (*const u8, u32, *mut i16, u32, *mut u32, u32) -> i32,
        data.as_ptr(), data.len() as u32, samples.as_mut_ptr(), 2 * VOICE_RATE,
        &raw mut size, VOICE_RATE
    );
    let count = (size as usize / 2).min(samples.len());
    let samples = samples[..count].iter();
    (code == Some(0)).then(|| samples.map(|&x| f32::from(x) / 32_768.0).collect())
}

fn answer<T: Default>(call: Call, kind: i32) -> Option<Result<T, ()>> {
    let mut failed = false;
    let done = call!(UTILS, 11, (u64, *mut bool) -> bool, call.0, &raw mut failed);
    if done != Some(true) {
        return None;
    }
    let mut value = T::default();
    let size = size_of::<T>() as i32;
    let ok = call!(
        UTILS, 13, (u64, Ptr, i32, i32, *mut bool) -> bool,
        call.0, (&raw mut value).cast(), size, kind, &raw mut failed
    );
    Some(if ok == Some(true) && !failed {
        Ok(value)
    } else {
        Err(())
    })
}

pub(crate) fn created(call: Call) -> Option<Result<SteamId, ()>> {
    let answer = answer::<Created>(call, CREATED)?;
    if let Ok(refused) = &answer
        && refused.result != RESULT_OK
    {
        log(&format!("steam: no room, result {}", refused.result));
    }
    Some(answer.and_then(|a| {
        (a.result == RESULT_OK && a.lobby != 0)
            .then_some(a.lobby)
            .ok_or(())
    }))
}

pub(crate) fn found(call: Call) -> Option<Result<i32, ()>> {
    let answer = answer::<u32>(call, FOUND)?;
    Some(answer.map(|count| count as i32))
}

pub(crate) fn entered(call: Call) -> Option<Result<SteamId, ()>> {
    let answer = answer::<Entered>(call, ENTERED)?;
    Some(answer.and_then(|a| {
        (a.response == RESULT_OK as u32)
            .then_some(a.lobby)
            .ok_or(())
    }))
}
