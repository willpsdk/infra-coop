use super::Edit;
use crate::patch::{
    held,
    player::{self, GUEST, HOST},
    ride, team,
};
use crate::{Ptr, console::log};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

// engine.dll 6905: CGameClient::SpawnPlayer and CGameClient::ActivatePlayer.
const SPAWN: usize = 0x0011_C8B0;
const ACTIVATE: usize = 0x0011_AD60;
// CGameServer::m_bLoadgame. Set while a save is loading, cleared as soon as the
// host is in. A client that joins with it set keeps the entity from the save.
const LOADING: usize = 0x0063_FD28;
const CLIENT_EDICT: usize = 0x0001_D854;

// server.dll 6905.
const CHECK_TRANSMIT: usize = 0x0014_3200;
const DISCONNECT: usize = 0x0014_4D60;
const FREE: usize = 0x0014_1850;
const TRANSMIT: usize = 0x2008;
const TRANSMIT_ALWAYS: usize = 0x200C;

static SPAWN_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ACTIVATE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static TRANSMIT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static DISCONNECT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static FREE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static HELD: AtomicBool = AtomicBool::new(false);
static KEPT: AtomicBool = AtomicBool::new(false);

type Client = unsafe extern "thiscall" fn(Ptr);
type CheckTransmit = unsafe extern "thiscall" fn(Ptr, Ptr, *const u16, i32);
type Disconnect = unsafe extern "thiscall" fn(Ptr, Ptr);

pub(in crate::patch) const ENGINE_EDITS: &[Edit] = &[
    Edit::hook(
        0x0034_E1B4,
        SPAWN,
        || spawn as *const () as usize,
        &SPAWN_ORIGINAL,
    ),
    Edit::hook(
        0x0034_E1B8,
        ACTIVATE,
        || activate as *const () as usize,
        &ACTIVATE_ORIGINAL,
    ),
];

pub(in crate::patch) const SERVER_EDITS: &[Edit] = &[
    Edit::hook(
        0x0054_8E7C,
        CHECK_TRANSMIT,
        || check_transmit as *const () as usize,
        &TRANSMIT_ORIGINAL,
    ),
    Edit::hook(
        0x0054_8E9C,
        DISCONNECT,
        || disconnect as *const () as usize,
        &DISCONNECT_ORIGINAL,
    ),
    Edit::hook(
        0x0054_8E70,
        FREE,
        || free as *const () as usize,
        &FREE_ORIGINAL,
    ),
];

// The stock join frees the entity on the edict and creates a new player, which
// throws away the guest's items, batteries and position. Join the way the host
// joins its own save instead when there is a player to come back to.
unsafe fn keep_player(client: Ptr, base: usize, original: Client) -> bool {
    let edict = unsafe { *client.byte_add(CLIENT_EDICT).cast::<Ptr>() };
    let loading = (base + LOADING) as *mut u8;
    if unsafe { player::slot_of(edict) } != GUEST
        || unsafe { player::on_edict(edict) }.is_none()
        || unsafe { loading.read() } != 0
    {
        unsafe { original(client) };
        return false;
    }
    unsafe {
        loading.write(1);
        original(client);
        loading.write(0);
    }
    true
}

unsafe extern "thiscall" fn spawn(client: Ptr) {
    let addr = SPAWN_ORIGINAL.load(Ordering::Acquire);
    let original: Client = unsafe { std::mem::transmute(addr) };
    if unsafe { keep_player(client, addr - SPAWN, original) } {
        KEPT.store(true, Ordering::Release);
        log("join: keeping the guest's existing player");
    }
}

unsafe extern "thiscall" fn activate(client: Ptr) {
    let addr = ACTIVATE_ORIGINAL.load(Ordering::Acquire);
    let original: Client = unsafe { std::mem::transmute(addr) };
    let edict = unsafe { *client.byte_add(CLIENT_EDICT).cast::<Ptr>() };
    let kept = unsafe { player::slot_of(edict) } == GUEST && KEPT.swap(false, Ordering::AcqRel);
    unsafe { keep_player(client, addr - ACTIVATE, original) };
    if unsafe { player::slot_of(edict) } == GUEST
        && let Some(guest) = unsafe { player::on_edict(edict) }
    {
        unsafe { player::release(guest) };
        if !kept {
            team::welcome();
        }
    }
}

// One bit per edict.
fn clear(bits: *mut u32, edict: usize) {
    if !bits.is_null() {
        unsafe { *bits.add(edict / 32) &= !(1 << (edict % 32)) };
    }
}

fn set(bits: *mut u32, edict: usize) {
    if !bits.is_null() {
        unsafe { *bits.add(edict / 32) |= 1 << (edict % 32) };
    }
}

// The engine leaves a player whose client is not active yet out of the snapshot,
// but an item can still mark its owner for sending. SV_CreatePacketEntities then
// aborts with "GetEntServerClass failed for ent 2". Send only what it lists.
unsafe extern "thiscall" fn check_transmit(this: Ptr, info: Ptr, indices: *const u16, count: i32) {
    let addr = TRANSMIT_ORIGINAL.load(Ordering::Acquire);
    let original: CheckTransmit = unsafe { std::mem::transmute(addr) };
    unsafe { original(this, info, indices, count) };

    let listed = unsafe { std::slice::from_raw_parts(indices, count.max(0) as usize) };
    for slot in HOST..=GUEST {
        // The list is sorted and the world is entity 0.
        if !listed
            .iter()
            .take(slot + 1)
            .any(|&i| usize::from(i) == slot)
        {
            clear(unsafe { *info.byte_add(TRANSMIT).cast() }, slot);
            clear(unsafe { *info.byte_add(TRANSMIT_ALWAYS).cast() }, slot);
        }
    }

    // On a ride the partner stands somewhere else than where they are seen.
    let viewer = unsafe { player::slot_of(*info.cast::<Ptr>()) };
    if let HOST | GUEST = viewer
        && let partner = HOST + GUEST - viewer
        && unsafe { ride::aboard(partner) }
    {
        for index in held::hidden_from(partner).chain([partner]) {
            if listed.iter().any(|&i| usize::from(i) == index) {
                set(unsafe { *info.byte_add(TRANSMIT).cast() }, index);
            }
        }
    }

    // Nobody sees the stand-in prop that shows their own item to others.
    for index in held::hidden_from(viewer) {
        unsafe {
            clear(*info.byte_add(TRANSMIT).cast(), index);
            clear(*info.byte_add(TRANSMIT_ALWAYS).cast(), index);
        }
    }
}

unsafe extern "thiscall" fn disconnect(this: Ptr, edict: Ptr) {
    if unsafe { player::slot_of(edict) } == GUEST
        && let Some(guest) = unsafe { player::on_edict(edict) }
        && unsafe { player::alive(guest) }
    {
        unsafe { player::hold(guest) };
        HELD.store(true, Ordering::Release);
        log("join: guest left, keeping their player for a reconnect");
        return;
    }
    let addr = DISCONNECT_ORIGINAL.load(Ordering::Acquire);
    let original: Disconnect = unsafe { std::mem::transmute(addr) };
    unsafe { original(this, edict) };
}

// CGameServer::RemoveClientFromGame frees the entity right after the disconnect.
unsafe extern "thiscall" fn free(this: Ptr, edict: Ptr) {
    if HELD.swap(false, Ordering::AcqRel) && unsafe { player::slot_of(edict) } == GUEST {
        return;
    }
    let addr = FREE_ORIGINAL.load(Ordering::Acquire);
    let original: Disconnect = unsafe { std::mem::transmute(addr) };
    unsafe { original(this, edict) };
}
