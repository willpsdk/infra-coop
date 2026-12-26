use super::{Edit, engine_base};
use crate::online::SteamId;
use crate::{CStr, Ptr, Text, room, steam};
use std::sync::atomic::{AtomicUsize, Ordering};

const SERVER_ID: usize = 0x60;
const SOCKETS: usize = 0x0069_4610;
const REMOTE_ID: usize = 7;

static CONNECT: AtomicUsize = AtomicUsize::new(0);
static REQUEST: AtomicUsize = AtomicUsize::new(0);
static RESTRICT: AtomicUsize = AtomicUsize::new(0);

type Connect = unsafe extern "thiscall" fn(Ptr, Text, Text);
type Request = unsafe extern "thiscall" fn(Ptr, *const SteamId);
type Restrict = unsafe extern "thiscall" fn(Ptr, Ptr, i32) -> bool;

pub(super) const EDITS: &[Edit] = &[
    Edit::bytes(0x0013_3AC3, &[0x8D, 0x43, 0xFF], &[0x89, 0xD8, 0x90]),
    Edit::hook(
        0x0034_0048,
        0x0006_5B30,
        || connect as *const () as usize,
        &CONNECT,
    ),
    Edit::hook(
        0x0069_4624,
        0x001A_A990,
        || request as *const () as usize,
        &REQUEST,
    ),
    Edit::hook(
        0x0035_0DBC,
        0x0013_3BF0,
        || restrict as *const () as usize,
        &RESTRICT,
    ),
];

unsafe extern "thiscall" fn connect(client: Ptr, public: Text, private: Text) {
    let through_steam = !public.is_null()
        && unsafe { CStr::from_ptr(public) }.to_bytes() == room::HOST_ADDRESS.as_bytes();
    let host = through_steam
        .then(room::host_to_join)
        .flatten()
        .unwrap_or(0);
    let original: Connect = unsafe { std::mem::transmute(CONNECT.load(Ordering::Acquire)) };
    unsafe {
        client
            .byte_add(SERVER_ID)
            .cast::<SteamId>()
            .write_unaligned(host);
        original(client, public, private);
    }
}

unsafe extern "thiscall" fn request(sockets: Ptr, from: *const SteamId) {
    let id = unsafe { from.read_unaligned() };
    if room::is_member(id) {
        steam::accept_packets(id);
        return;
    }
    let original: Request = unsafe { std::mem::transmute(REQUEST.load(Ordering::Acquire)) };
    unsafe { original(sockets, from) };
}

type Remote = unsafe extern "thiscall" fn(Ptr, Ptr) -> SteamId;

unsafe fn account(base: usize, address: Ptr) -> SteamId {
    let sockets = (base + SOCKETS) as Ptr;
    let remote: Remote = unsafe { std::mem::transmute(crate::command::method(sockets, REMOTE_ID)) };
    unsafe { remote(sockets, address) }
}

pub(super) unsafe fn identity(address: Ptr) -> Option<u64> {
    const IP: u32 = 3;
    let parts = unsafe { address.cast::<[u32; 3]>().read() };
    if parts[0] != IP {
        return None;
    }
    match unsafe { account(engine_base()?, address) } {
        0 => Some(u64::from(parts[1]) << 16 | u64::from(parts[2] & 0xFFFF)),
        account => Some(account),
    }
}

unsafe extern "thiscall" fn restrict(server: Ptr, address: Ptr, socket: i32) -> bool {
    let original: Restrict = unsafe { std::mem::transmute(RESTRICT.load(Ordering::Acquire)) };
    if unsafe { original(server, address, socket) } {
        return true;
    }
    let Some(base) = engine_base() else {
        return false;
    };
    room::is_member(unsafe { account(base, address) })
}
