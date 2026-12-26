use super::Edit;
use crate::patch::{
    held,
    player::{self, HOST},
    ride, team,
};
use crate::{Ptr, console::log};
use std::sync::atomic::{AtomicUsize, Ordering};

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
// The slot whose player outlives their client, for the moment that takes.
static HELD: AtomicUsize = AtomicUsize::new(0);
// Slots, one bit each, whose player was there already.
static KEPT: AtomicUsize = AtomicUsize::new(0);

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
    if unsafe { player::slot_of(edict) } <= HOST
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
        let edict = unsafe { *client.byte_add(CLIENT_EDICT).cast::<Ptr>() };
        let slot = unsafe { player::slot_of(edict) };
        KEPT.fetch_or(1 << slot, Ordering::AcqRel);
        log(&format!("join: keeping the existing player of slot {slot}"));
    }
}

unsafe extern "thiscall" fn activate(client: Ptr) {
    let addr = ACTIVATE_ORIGINAL.load(Ordering::Acquire);
    let original: Client = unsafe { std::mem::transmute(addr) };
    let edict = unsafe { *client.byte_add(CLIENT_EDICT).cast::<Ptr>() };
    let slot = unsafe { player::slot_of(edict) };
    let kept = KEPT.fetch_and(!(1 << slot), Ordering::AcqRel) & (1 << slot) != 0;
    unsafe { keep_player(client, addr - ACTIVATE, original) };
    if slot > HOST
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
    for slot in player::slots() {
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

    // Nobody sees a body that nobody plays, nor what it carries.
    let viewer = unsafe { player::slot_of(*info.cast::<Ptr>()) };
    let hide = |index: usize| unsafe {
        clear(*info.byte_add(TRANSMIT).cast(), index);
        clear(*info.byte_add(TRANSMIT_ALWAYS).cast(), index);
    };
    let empty = player::slots().filter(|&slot| slot > HOST && slot != viewer);
    let empty: Vec<_> = empty
        .filter_map(|slot| Some((slot, unsafe { player::left_behind(slot) }?)))
        .collect();
    for &(slot, _) in &empty {
        hide(slot);
    }
    if !empty.is_empty() {
        for index in listed.iter().map(|&i| usize::from(i)) {
            let thing = unsafe { player::entity_on(player::edict(index)) };
            let holder = thing.and_then(|thing| unsafe { player::parent(thing) });
            if holder.is_some_and(|holder| empty.iter().any(|&(_, body)| body == holder)) {
                hide(index);
            }
        }
    }

    // On a ride the others stand somewhere else than where they are seen.
    let riders = player::slots()
        .filter(|&slot| viewer != 0 && slot != viewer && unsafe { ride::aboard(slot) });
    for rider in riders {
        for index in held::hidden_from(rider).chain([rider]) {
            if listed.iter().any(|&i| usize::from(i) == index) {
                set(unsafe { *info.byte_add(TRANSMIT).cast() }, index);
            }
        }
    }

    // Nobody sees the stand-in prop that shows their own item to others.
    for index in held::hidden_from(viewer) {
        hide(index);
    }
}

unsafe extern "thiscall" fn disconnect(this: Ptr, edict: Ptr) {
    let slot = unsafe { player::slot_of(edict) };
    if slot > HOST
        && let Some(guest) = unsafe { player::on_edict(edict) }
        && unsafe { player::alive(guest) }
    {
        unsafe { player::hold(guest) };
        HELD.store(slot, Ordering::Release);
        log("join: guest left, keeping their player for a reconnect");
        return;
    }
    let addr = DISCONNECT_ORIGINAL.load(Ordering::Acquire);
    let original: Disconnect = unsafe { std::mem::transmute(addr) };
    unsafe { original(this, edict) };
}

// CGameServer::RemoveClientFromGame frees the entity right after the disconnect.
unsafe extern "thiscall" fn free(this: Ptr, edict: Ptr) {
    let held = HELD.swap(0, Ordering::AcqRel);
    if held != 0 && unsafe { player::slot_of(edict) } == held {
        return;
    }
    let addr = FREE_ORIGINAL.load(Ordering::Acquire);
    let original: Disconnect = unsafe { std::mem::transmute(addr) };
    unsafe { original(this, edict) };
}
