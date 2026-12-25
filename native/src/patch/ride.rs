//! Rides for two. On the metro and the raft a player really stands in a still
//! copy of the cabin, while a `point_viewproxy` shows them the moving one. It has
//! room for one player, so the partner was left behind on the track. Here every
//! one of them gets a twin for the guest. The twin has the same name, so what a
//! map tells the one reaches the other as well.

use super::player::{self, GUEST, HOST};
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
// Marks the twin, also in a saved game.
const TARGET: usize = 0xB4;
// Networked, so that the partner's game knows whose view it is.
const OWNER: usize = 0x144;
const SET_OWNER: usize = 18;
const TWIN: &std::ffi::CStr = c"infra_mp_twin";
// The raft leaves with the first to step on it, and there is no other way on.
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
    // By handle, the host's and the guest's.
    pairs: Vec<[u32; 2]>,
    found: bool,
    // What a map asked for before the host was in.
    early: Vec<(u32, Order)>,
}

static RIDES: Mutex<Rides> = Mutex::new(Rides {
    pairs: Vec::new(),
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
            pairs: Vec::new(),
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

unsafe fn is_twin(entity: Ptr) -> bool {
    unsafe { player::text_at(entity, TARGET) == TWIN }
}

unsafe fn riding(entity: Ptr, player: Ptr) -> bool {
    unsafe { cameras::view(player) == player::handle(entity) }
}

unsafe fn obey(this: Ptr, data: *mut Ptr, order: Order) {
    if !session::coop_active() {
        return unsafe { run(this, data, order) };
    }
    let slot = if unsafe { is_twin(this) } {
        GUEST
    } else {
        HOST
    };
    let Some(player) = (unsafe { player::connected(slot) }) else {
        if slot == HOST
            && let Ok(mut rides) = RIDES.lock()
        {
            rides.early.push((unsafe { player::handle(this) }, order));
        }
        return;
    };
    // Whoever set it off, or both when the story did.
    let by = unsafe { player::slot_of_entity(*data) };
    let starts = matches!(order, Order::Enable | Order::Offset);
    if by != 0 && by != slot || unsafe { riding(this, player) } == starts {
        return;
    }
    unsafe { act(this, player, data, order) };
    if order == Order::Offset
        && unsafe { player::name(this) }
            .to_bytes()
            .eq_ignore_ascii_case(TOGETHER)
        && let Some(partner) = unsafe { player::connected(HOST + GUEST - slot) }
        && unsafe { player::alive(partner) }
    {
        // Their own ride begins once they are there.
        unsafe { team::stand_beside(partner, player) };
    }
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

unsafe fn twin_of(original: Ptr) -> Option<Ptr> {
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
                (c"target", TWIN),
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

// Every ride of this map, with its twin. A saved game may have brought one.
unsafe fn find(base: usize) -> Vec<[u32; 2]> {
    let (twins, originals): (Vec<Ptr>, Vec<Ptr>) = unsafe { held::entities(base) }
        .into_iter()
        .filter(|&entity| unsafe { *entity.cast::<usize>() } == base + METHODS)
        .partition(|&entity| unsafe { is_twin(entity) });
    originals
        .into_iter()
        .filter_map(|original| unsafe {
            let name = player::name(original);
            let twin = twins.iter().copied().find(|&t| player::name(t) == name);
            let twin = twin.or_else(|| twin_of(original))?;
            Some([player::handle(original), player::handle(twin)])
        })
        .collect()
}

// The player in this slot is on a ride, away from where they stand.
pub(super) unsafe fn aboard(slot: usize) -> bool {
    let Ok(rides) = RIDES.lock() else {
        return false;
    };
    let mut own = rides.pairs.iter().filter_map(|pair| pair.get(slot - 1));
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
        let pairs = unsafe { find(base) };
        if let Ok(mut rides) = RIDES.lock() {
            rides.pairs = pairs;
            rides.found = true;
        }
    }
    let (pairs, early) = match RIDES.lock() {
        Ok(rides) if rides.pairs.is_empty() => return,
        Ok(mut rides) => (rides.pairs.clone(), std::mem::take(&mut rides.early)),
        Err(_) => return,
    };
    for (ride, order) in early {
        if let Some(ride) = unsafe { player::from_handle(ride) } {
            unsafe { begin_ride(ride, host, order) };
        }
    }
    let guest = unsafe { player::connected(GUEST) };
    for pair in pairs {
        let [Some(hosts), Some(guests)] = pair.map(|ride| unsafe { player::from_handle(ride) })
        else {
            continue;
        };
        unsafe {
            show_owner(hosts, Some(host));
            show_owner(guests, guest);
        }
        let Some(guest) = guest else { continue };
        // Someone who came in by a new level, a respawn or a rejoin.
        let (ride, player, partner) = match unsafe { (riding(hosts, host), riding(guests, guest)) }
        {
            (true, false) => (guests, guest, host),
            (false, true) => (hosts, host, guest),
            _ => continue,
        };
        if unsafe { player::alive(player) }
            && unsafe { cameras::own_eyes(player) }
            && team::distance(&unsafe { player::origin(player) }, &unsafe {
                player::origin(partner)
            }) < CABIN
        {
            unsafe { begin_ride(ride, player, Order::Enable) };
        }
    }
}
