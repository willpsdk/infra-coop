//! Lets the two people in a room play over Steam. The engine can already send
//! its packets through Steam, but only for matches made by its own matchmaking.

use super::{Edit, engine_base};
use crate::online::SteamId;
use crate::{CStr, Ptr, Text, room, steam};
use std::sync::atomic::{AtomicUsize, Ordering};

// engine.dll 6905. CBaseClientState's Steam account of the server. The engine
// never clears it, and prefers it over the address when it is set.
const SERVER_ID: usize = 0x60;
// The engine's Steam sockets, and GetSteamIDForRemote in their vtable.
const SOCKETS: usize = 0x0069_4610;
const REMOTE_ID: usize = 7;

static CONNECT: AtomicUsize = AtomicUsize::new(0);
static REQUEST: AtomicUsize = AtomicUsize::new(0);
static RESTRICT: AtomicUsize = AtomicUsize::new(0);

type Connect = unsafe extern "thiscall" fn(Ptr, Text, Text);
type Request = unsafe extern "thiscall" fn(Ptr, *const SteamId);
type Restrict = unsafe extern "thiscall" fn(Ptr, Ptr, i32) -> bool;

pub(super) const EDITS: &[Edit] = &[
    // CBaseServer::CheckChallengeType turns away an empty Steam ticket, which is
    // all a player has whose Steam is offline. The server does not check tickets
    // while sv_lan is on.
    Edit::bytes(0x0013_3AC3, &[0x8D, 0x43, 0xFF], &[0x89, 0xD8, 0x90]),
    Edit::hook(
        0x0034_0048,
        0x0006_5B30,
        || connect as *const () as usize,
        &CONNECT,
    ),
    // The callback for a P2PSessionRequest_t, inside the sockets object.
    Edit::hook(
        0x0069_4624,
        0x001A_A990,
        || request as *const () as usize,
        &REQUEST,
    ),
    // CGameServer::CheckIPRestrictions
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

// Someone wants to send us packets through Steam.
unsafe extern "thiscall" fn request(sockets: Ptr, from: *const SteamId) {
    let id = unsafe { from.read_unaligned() };
    if room::is_member(id) {
        steam::accept_packets(id);
        return;
    }
    let original: Request = unsafe { std::mem::transmute(REQUEST.load(Ordering::Acquire)) };
    unsafe { original(sockets, from) };
}

// A LAN server turns away every address from outside, and the made-up address
// of a Steam connection counts as one.
unsafe extern "thiscall" fn restrict(server: Ptr, address: Ptr, socket: i32) -> bool {
    type Remote = unsafe extern "thiscall" fn(Ptr, Ptr) -> SteamId;
    let original: Restrict = unsafe { std::mem::transmute(RESTRICT.load(Ordering::Acquire)) };
    if unsafe { original(server, address, socket) } {
        return true;
    }
    let Some(base) = engine_base() else {
        return false;
    };
    let sockets = (base + SOCKETS) as Ptr;
    let remote: Remote = unsafe { std::mem::transmute(crate::command::method(sockets, REMOTE_ID)) };
    room::is_member(unsafe { remote(sockets, address) })
}
