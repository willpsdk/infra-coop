//! Rides for several. On the metro and the raft a player really stands in a still
//! copy of the cabin, while a `point_viewproxy` shows them the moving one. It has
//! room for one player, so everyone else was left behind on the track. Here every
//! one of them gets a twin for each guest. The twins have the same name, so what a
//! map tells the one reaches the others as well.

use super::player::{self, HOST, PLAYERS};
use super::{Edit, cameras, held, reading, team};
use crate::{Ptr, command::method, console::log, session};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

// server.dll 6905.
const METHODS: usize = 0x005C_3FBC;
const ENABLE: usize = 0x002A_AFF0;
const DISABLE: usize = 0x002A_A5E0;
const TELEPORT: usize = 0x002A_A5F0;
const OFFSET: usize = 0x002A_B030;
const INPUT: usize = 0x18;
// CPointViewProxy: its player, then everything but the parent's state.
const PLAYER: usize = 0x360;
const SETTINGS: [std::ops::Range<usize>; 3] = [0x364..0x374, 0x378..0x38C, 0x394..0x395];
const SPAWNFLAGS: usize = 0x2FC;
// Marks a twin, also in a saved game.
const TARGET: usize = 0xB4;
// Networked, so that the others' games know whose view it is.
const OWNER: usize = 0x144;
const SET_OWNER: usize = 18;
const TWINS: [&std::ffi::CStr; PLAYERS - HOST] =
    [c"infra_mp_twin", c"infra_mp_twin_3", c"infra_mp_twin_4"];
const TOGETHER: &[u8] = b"raft_viewproxy";
// A still cabin is no larger than this, and far from everything else.
const CABIN: f32 = 200.0;

type Input = unsafe extern "thiscall" fn(Ptr, *mut Ptr);

#[derive(Clone, Copy, PartialEq)]
enum Order {
    Enable,
    Disable,
    Teleport,
    Offset,
}

struct Rides {
    // By handle, one for each player.
    sets: Vec<[u32; PLAYERS]>,
    found: bool,
    // What a map asked for before the host was in.
    early: Vec<(u32, Order)>,
}

static RIDES: Mutex<Rides> = Mutex::new(Rides {
    sets: Vec::new(),
    found: false,
    early: Vec::new(),
});
static ORIGINALS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x006E_BE2C + INPUT,
        ENABLE,
        || on_enable as *const () as usize,
        &ORIGINALS[0],
    ),
    Edit::hook(
        0x006E_BE68 + INPUT,
        DISABLE,
        || on_disable as *const () as usize,
        &ORIGINALS[1],
    ),
    Edit::hook(
        0x006E_BEA4 + INPUT,
        TELEPORT,
        || on_teleport as *const () as usize,
        &ORIGINALS[2],
    ),
    Edit::hook(
        0x006E_BEE0 + INPUT,
        OFFSET,
        || on_offset as *const () as usize,
        &ORIGINALS[3],
    ),
];

pub(super) fn begin() {
    if let Ok(mut rides) = RIDES.lock() {
        *rides = Rides {
            sets: Vec::new(),
            found: false,
            early: Vec::new(),
        };
    }
}

unsafe extern "thiscall" fn on_enable(this: Ptr, data: *mut Ptr) {
    unsafe { obey(this, data, Order::Enable) };
}

unsafe extern "thiscall" fn on_disable(this: Ptr, data: *mut Ptr) {
    unsafe { obey(this, data, Order::Disable) };
}

unsafe extern "thiscall" fn on_teleport(this: Ptr, data: *mut Ptr) {
    unsafe { obey(this, data, Order::Teleport) };
}

unsafe extern "thiscall" fn on_offset(this: Ptr, data: *mut Ptr) {
    unsafe { obey(this, data, Order::Offset) };
}

// Which player it is for.
unsafe fn slot_of(entity: Ptr) -> usize {
    let mark = unsafe { player::text_at(entity, TARGET) };
    TWINS
        .iter()
        .position(|&twin| twin == mark)
        .map_or(HOST, |guest| HOST + 1 + guest)
}

unsafe fn riding(entity: Ptr, player: Ptr) -> bool {
    unsafe { cameras::view(player) == player::handle(entity) }
}

unsafe fn obey(this: Ptr, data: *mut Ptr, order: Order) {
    if !session::coop_active() {
        return unsafe { run(this, data, order) };
    }
    let slot = unsafe { slot_of(this) };
    let Some(player) = (unsafe { player::connected(slot) }) else {
        if slot == HOST
            && let Ok(mut rides) = RIDES.lock()
        {
            rides.early.push((unsafe { player::handle(this) }, order));
        }
        return;
    };
    // Whoever set it off, or everyone when the story did.
    let by = unsafe { player::slot_of_entity(*data) };
    let starts = matches!(order, Order::Enable | Order::Offset);
    if by != 0 && by != slot || unsafe { riding(this, player) } == starts {
        return;
    }
    let from = unsafe { player::origin(player) };
    unsafe { act(this, player, data, order) };
    if !starts {
        return;
    }
    for (other_slot, other) in unsafe { player::others(slot) } {
        let near = team::distance(&unsafe { player::origin(other) }, &from) < CABIN;
        if near
            && unsafe { player::alive(other) && cameras::own_eyes(other) }
            && let Some(ride) = unsafe { ride_of(this, other_slot) }
        {
            unsafe { begin_ride(ride, other, order) };
        }
    }
    let raft = unsafe { player::name(this) }
        .to_bytes()
        .eq_ignore_ascii_case(TOGETHER);
    if raft && order == Order::Offset {
        team::request_save();
    }
}

unsafe fn ride_of(ride: Ptr, slot: usize) -> Option<Ptr> {
    let handle = unsafe { player::handle(ride) };
    let own = {
        let rides = RIDES.lock().ok()?;
        let set = rides.sets.iter().find(|set| set.contains(&handle))?;
        *set.get(slot - HOST)?
    };
    unsafe { player::from_handle(own) }
}

unsafe fn act(this: Ptr, player: Ptr, data: *mut Ptr, order: Order) {
    unsafe {
        *this.byte_add(PLAYER).cast::<u32>() = player::handle(player);
        reading::acting_for(player, || run(this, data, order));
        log(&format!(
            "ride: player {} {}",
            player::slot_of_entity(player),
            if riding(this, player) {
                "rides along"
            } else {
                "is back"
            }
        ));
    }
}

unsafe fn run(this: Ptr, data: *mut Ptr, order: Order) {
    let original = ORIGINALS[order as usize].load(Ordering::Acquire);
    let input: Input = unsafe { std::mem::transmute(original) };
    unsafe { input(this, data) };
}

unsafe fn begin_ride(this: Ptr, player: Ptr, order: Order) {
    let mut data = [std::ptr::null_mut(); 12];
    data[0] = player;
    unsafe { act(this, player, data.as_mut_ptr(), order) };
}

unsafe fn twin_of(original: Ptr, mark: &std::ffi::CStr) -> Option<Ptr> {
    unsafe {
        let flags = std::ffi::CString::new(
            original
                .byte_add(SPAWNFLAGS)
                .cast::<u32>()
                .read()
                .to_string(),
        );
        let twin = held::spawn(
            c"point_viewproxy",
            &[
                (c"targetname", player::name(original)),
                (c"target", mark),
                (c"spawnflags", &flags.ok()?),
            ],
        )?;
        for part in SETTINGS {
            let (from, to) = (original.byte_add(part.start), twin.byte_add(part.start));
            std::ptr::copy_nonoverlapping(from.cast::<u8>(), to.cast::<u8>(), part.len());
        }
        Some(twin)
    }
}

// Every ride of this map, with its twins. A saved game may have brought some.
unsafe fn find(base: usize) -> Vec<[u32; PLAYERS]> {
    let (twins, originals): (Vec<Ptr>, Vec<Ptr>) = unsafe { held::entities(base) }
        .into_iter()
        .filter(|&entity| unsafe { *entity.cast::<usize>() } == base + METHODS)
        .partition(|&entity| unsafe { slot_of(entity) } != HOST);
    originals
        .into_iter()
        .filter_map(|original| unsafe {
            let name = player::name(original);
            let mut set = [player::handle(original); PLAYERS];
            for (slot, mark) in (HOST + 1..).zip(TWINS) {
                let twin = twins
                    .iter()
                    .copied()
                    .find(|&twin| player::name(twin) == name && slot_of(twin) == slot);
                let twin = twin.or_else(|| twin_of(original, mark))?;
                set[slot - HOST] = player::handle(twin);
            }
            Some(set)
        })
        .collect()
}

// The player in this slot is on a ride, away from where they stand.
pub(super) unsafe fn aboard(slot: usize) -> bool {
    let Ok(rides) = RIDES.lock() else {
        return false;
    };
    let mut own = rides.sets.iter().filter_map(|set| set.get(slot - 1));
    unsafe { player::connected(slot) }
        .is_some_and(|player| own.any(|&ride| unsafe { cameras::view(player) } == ride))
}

unsafe fn show_owner(ride: Ptr, player: Option<Ptr>) {
    type SetOwner = unsafe extern "thiscall" fn(Ptr, Ptr);
    let owner = player.filter(|&player| unsafe { riding(ride, player) });
    let handle = owner.map_or(u32::MAX, |owner| unsafe { player::handle(owner) });
    if unsafe { *ride.byte_add(OWNER).cast::<u32>() } != handle {
        let set: SetOwner = unsafe { std::mem::transmute(method(ride, SET_OWNER)) };
        unsafe { set(ride, owner.unwrap_or(std::ptr::null_mut())) };
    }
}

pub(super) unsafe fn frame(host: Ptr) {
    let Some(base) = player::server() else { return };
    let Ok(found) = RIDES.lock().map(|rides| rides.found) else {
        return;
    };
    if !found {
        let sets = unsafe { find(base) };
        if let Ok(mut rides) = RIDES.lock() {
            rides.sets = sets;
            rides.found = true;
        }
    }
    let (sets, early) = match RIDES.lock() {
        Ok(rides) if rides.sets.is_empty() => return,
        Ok(mut rides) => (rides.sets.clone(), std::mem::take(&mut rides.early)),
        Err(_) => return,
    };
    for (ride, order) in early {
        if let Some(ride) = unsafe { player::from_handle(ride) } {
            unsafe { begin_ride(ride, host, order) };
        }
    }
    for set in sets {
        let rides = set.map(|ride| unsafe { player::from_handle(ride) });
        for (slot, ride) in player::slots().zip(rides) {
            if let Some(ride) = ride {
                unsafe { show_owner(ride, player::connected(slot)) };
            }
        }
        let own = |slot: usize| rides[slot - HOST];
        let is_riding =
            |slot, player| own(slot).is_some_and(|ride| unsafe { riding(ride, player) });
        let everyone: Vec<_> = unsafe { player::everyone() }.collect();
        let Some(&(_, rider)) = everyone.iter().find(|&&(slot, p)| is_riding(slot, p)) else {
            continue;
        };
        // Someone who came in by a new level, a respawn or a rejoin.
        for &(slot, player) in everyone.iter().filter(|&&(slot, p)| !is_riding(slot, p)) {
            let away = team::distance(&unsafe { player::origin(player) }, &unsafe {
                player::origin(rider)
            });
            if let Some(ride) = own(slot)
                && away < CABIN
                && unsafe { player::alive(player) && cameras::own_eyes(player) }
            {
                unsafe { begin_ride(ride, player, Order::Enable) };
            }
        }
    }
}
