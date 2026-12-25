//! The parts of Steamworks that co-op needs, through the interfaces the engine
//! has already opened. Nothing here is loaded or initialised by the plugin.

use crate::console::log;
use crate::online::{Call, SteamId};
use crate::{Ptr, Text, command::method, patch::engine_base};
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};

// Steam3Client(), engine.dll 6905. Returns the engine's CSteamAPIContext.
const CONTEXT: usize = 0x0009_6640;
const USER: usize = 0x00;
const FRIENDS: usize = 0x04;
const UTILS: usize = 0x08;
const MATCHMAKING: usize = 0x0C;
const NETWORKING: usize = 0x1C;

// Search results include the room, the friends list does not show it.
const LOBBY_INVISIBLE: i32 = 3;
const DISTANCE_WORLDWIDE: i32 = 3;
const RESULT_OK: i32 = 1;

// The engine's own ISteamNetworking while something else stands in for it.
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

// Makes the engine's Steam sockets use another object, or Steam's again.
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

// Steam ids come back through a hidden pointer, as for any C++ class.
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

// Whether Steam is connected. In its offline mode it still knows who is signed in,
// but every room it is asked for fails.
fn online() -> bool {
    call!(USER, 1, () -> bool,) == Some(true)
}

pub(crate) fn me() -> Option<SteamId> {
    id!(USER, 2, (),)
}

pub(crate) fn name(who: SteamId) -> String {
    text(call!(FRIENDS, 7, (SteamId) -> Text, who))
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

// None while Steam is still working on it.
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

// How many lobbies the search found.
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
