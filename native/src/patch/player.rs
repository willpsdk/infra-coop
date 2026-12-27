use crate::{Ptr, Text, command::method, session};
use std::ffi::CStr;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicUsize, Ordering};

// server.dll 6905. Slot numbers are 1-based, the host is always slot 1.
pub(crate) const HOST: usize = 1;
// How many can play together.
pub(crate) const PLAYERS: usize = 4;

pub(crate) fn slots() -> RangeInclusive<usize> {
    HOST..=PLAYERS
}

// Everyone who is in the game, with their slots, the host first.
pub(crate) unsafe fn everyone() -> impl Iterator<Item = (usize, Ptr)> {
    slots().filter_map(|slot| Some((slot, unsafe { connected(slot) }?)))
}

pub(crate) unsafe fn others(slot: usize) -> impl Iterator<Item = (usize, Ptr)> {
    unsafe { everyone() }.filter(move |&(other, _)| other != slot)
}

const GLOBALS: usize = 0x0078_BD00;
const ENTITIES: usize = 0x0069_0770;
const EDICTS: usize = 0x58;
const EDICT_SIZE: usize = 16;
const FLAGS_ADD: usize = 0x000C_B4C0;
const FLAGS_REMOVE: usize = 0x000C_B520;
const SOLID_FLAGS: usize = 0x000E_FF10;
const COLLISION: usize = 0xE8;
const SOLID: usize = 0x108;
const NOT_SOLID: u32 = 4;

const FL_GODMODE: i32 = 1 << 14;
const FL_NOTARGET: i32 = 1 << 15;
const FL_AIMTARGET: i32 = 1 << 16;
const FL_DONTTOUCH: i32 = 1 << 22;

const ENGINE_SERVER: usize = 0x0078_BD08;
const MAP_NAME: usize = 0x3C;
const TRACE_ENTITY: usize = 0x0024_29D0;
const PLAYER_SOLID: u32 = 0x0201_400B;
const ENTITY_FLAGS: usize = 0xC8;
const ORIGIN_DIRTY: u32 = 1 << 11;
const CALC_ORIGIN: usize = 0x000B_99E0;
const MODEL: usize = 0xAC;
const NAME: usize = 0xD0;
// m_hMoveParent
const PARENT: usize = 0xDC;
const FLAGS: usize = 0xCC;
const ORIGIN: usize = 0x1CC;
const ANGLES: usize = 0x1D8;
pub(super) const SET_LOCAL_ORIGIN: usize = 0x000B_E2B0;
const PHYSICS_BODY: usize = 0x14C;
// CBaseEntity::EyePosition and EyeAngles
const EYE_POSITION: usize = 0x200 / 4;
const EYE_ANGLES: usize = 0x204 / 4;

static BASE: AtomicUsize = AtomicUsize::new(0);
// One bit per slot.
static HELD: AtomicUsize = AtomicUsize::new(0);

pub(crate) type Vector = [f32; 3];

type GetEntity = unsafe extern "thiscall" fn(Ptr) -> Ptr;
type Test = unsafe extern "thiscall" fn(Ptr) -> bool;
pub(super) type SetVector = unsafe extern "thiscall" fn(Ptr, *const Vector);
type SetInt = unsafe extern "thiscall" fn(Ptr, i32);

pub(super) fn attach(server: Option<usize>) {
    BASE.store(server.unwrap_or(0), Ordering::Release);
}

pub(crate) fn server() -> Option<usize> {
    match BASE.load(Ordering::Acquire) {
        0 => None,
        base => Some(base),
    }
}

pub(crate) unsafe fn edict(slot: usize) -> Ptr {
    let Some(base) = server() else {
        return std::ptr::null_mut();
    };
    let globals = unsafe { *((base + GLOBALS) as *const Ptr) };
    if globals.is_null() {
        return globals;
    }
    let first = unsafe { *globals.byte_add(EDICTS).cast::<Ptr>() };
    if first.is_null() {
        return first;
    }
    unsafe { first.byte_add(slot * EDICT_SIZE) }
}

pub(crate) unsafe fn slot_of(target: Ptr) -> usize {
    slots()
        .find(|&slot| unsafe { edict(slot) } == target && !target.is_null())
        .unwrap_or(0)
}

// The player entity on an edict, if the edict carries one.
pub(crate) unsafe fn on_edict(edict: Ptr) -> Option<Ptr> {
    unsafe { entity_on(edict) }.filter(|&entity| unsafe { is_player(entity) })
}

pub(crate) unsafe fn entity_on(edict: Ptr) -> Option<Ptr> {
    if edict.is_null() {
        return None;
    }
    // edict_t::m_pUnk
    let unknown = unsafe { *edict.byte_add(0x0C).cast::<Ptr>() };
    if unknown.is_null() {
        return None;
    }
    let get: GetEntity = unsafe { std::mem::transmute(method(unknown, 5)) };
    let entity = unsafe { get(unknown) };
    (!entity.is_null()).then_some(entity)
}

pub(crate) unsafe fn in_slot(slot: usize) -> Option<Ptr> {
    unsafe { on_edict(edict(slot)) }
}

pub(crate) unsafe fn is_player(entity: Ptr) -> bool {
    let test: Test = unsafe { std::mem::transmute(method(entity, 0x154 / 4)) };
    unsafe { test(entity) }
}

// CBaseEntity::GetRefEHandle, as other entities store it.
pub(crate) unsafe fn handle(entity: Ptr) -> u32 {
    type Handle = unsafe extern "thiscall" fn(Ptr) -> *const u32;
    let get: Handle = unsafe { std::mem::transmute(method(entity, 2)) };
    unsafe { *get(entity) }
}

// The entity a handle stands for, if it still exists.
pub(crate) unsafe fn from_handle(handle: u32) -> Option<Ptr> {
    if handle == u32::MAX {
        return None;
    }
    let list = unsafe { *((server()? + ENTITIES) as *const Ptr) };
    if list.is_null() {
        return None;
    }
    // Entries of pointer and serial number, 24 bytes apart.
    let entry = unsafe { list.byte_add((handle & 0xFFFF) as usize * 24 + 4) };
    let (entity, serial) = unsafe { (*entry.cast::<Ptr>(), *entry.byte_add(4).cast::<u32>()) };
    (serial == handle >> 16 && !entity.is_null()).then_some(entity)
}

// What it is fixed to, if anything.
pub(crate) unsafe fn parent(entity: Ptr) -> Option<Ptr> {
    unsafe { from_handle(*entity.byte_add(PARENT).cast::<u32>()) }
}

// The lift or train that a thing in it belongs to, or the thing itself.
pub(crate) unsafe fn root(entity: Ptr) -> Ptr {
    let mut root = entity;
    // Bounded, in case two ever hang on each other.
    for _ in 0..16 {
        match unsafe { parent(root) } {
            Some(parent) => root = parent,
            None => break,
        }
    }
    root
}

pub(crate) unsafe fn alive(entity: Ptr) -> bool {
    let test: Test = unsafe { std::mem::transmute(method(entity, 0x114 / 4)) };
    unsafe { test(entity) }
}

unsafe fn set_flag(base: usize, player: Ptr, function: usize, flag: i32) {
    let set: SetInt = unsafe { std::mem::transmute(base + function) };
    unsafe { set(player, flag) };
}

unsafe fn set_solid(base: usize, player: Ptr, solid: bool) {
    let current = u32::from(unsafe { *player.byte_add(SOLID).cast::<u16>() });
    let wanted = if solid {
        current & !NOT_SOLID
    } else {
        current | NOT_SOLID
    };
    let set: SetInt = unsafe { std::mem::transmute(base + SOLID_FLAGS) };
    unsafe { set(player.byte_add(COLLISION), wanted as i32) };
}

// A player without a client cannot act. Take the body out of the world, but
// keep the entity with its items, batteries and position for the next join.
pub(crate) unsafe fn hold(player: Ptr) {
    let Some(base) = server() else { return };
    HELD.fetch_or(1 << unsafe { slot_of_entity(player) }, Ordering::AcqRel);
    unsafe {
        set_flag(base, player, FLAGS_REMOVE, FL_AIMTARGET);
        for flag in [FL_GODMODE, FL_NOTARGET, FL_DONTTOUCH] {
            set_flag(base, player, FLAGS_ADD, flag);
        }
        set_solid(base, player, false);
        set_moving(player, false);
    }
}

// The physics body goes by its own gravity and takes the player with it. Without
// a floor to stand on, the player would sink for as long as the client loads.
unsafe fn set_moving(player: Ptr, moving: bool) {
    type Enable = unsafe extern "thiscall" fn(Ptr, bool);
    let body = unsafe { *player.byte_add(PHYSICS_BODY).cast::<Ptr>() };
    if !body.is_null() {
        // IPhysicsObject::EnableMotion
        let enable: Enable = unsafe { std::mem::transmute(method(body, 0x3C / 4)) };
        unsafe { enable(body, moving) };
    }
}

pub(crate) unsafe fn release(player: Ptr) {
    let Some(base) = server() else { return };
    HELD.fetch_and(!(1 << unsafe { slot_of_entity(player) }), Ordering::AcqRel);
    unsafe {
        for flag in [FL_GODMODE, FL_NOTARGET, FL_DONTTOUCH] {
            set_flag(base, player, FLAGS_REMOVE, flag);
        }
        set_flag(base, player, FLAGS_ADD, FL_AIMTARGET);
        set_solid(base, player, true);
        set_moving(player, true);
    }
}

pub(crate) fn is_held(slot: usize) -> bool {
    HELD.load(Ordering::Acquire) & (1 << slot) != 0
}

// Holding is process state, the restored or new entity starts without it.
pub(crate) fn forget_hold() {
    HELD.store(0, Ordering::Release);
}

// The player in a slot that has a client behind it.
pub(crate) unsafe fn connected(slot: usize) -> Option<Ptr> {
    let edict = unsafe { edict(slot) };
    if !session::has_player(edict as usize) {
        return None;
    }
    unsafe { on_edict(edict) }
}

// A body that nobody plays: whoever left it may come back for their things, also
// from a saved game.
pub(crate) unsafe fn left_behind(slot: usize) -> Option<Ptr> {
    if unsafe { connected(slot) }.is_some() {
        return None;
    }
    unsafe { in_slot(slot) }
}

pub(crate) unsafe fn slot_of_entity(entity: Ptr) -> usize {
    slots()
        .find(|&slot| !entity.is_null() && unsafe { in_slot(slot) } == Some(entity))
        .unwrap_or(0)
}

unsafe fn string(text: Text) -> &'static CStr {
    if text.is_null() {
        c""
    } else {
        unsafe { CStr::from_ptr(text) }
    }
}

pub(crate) unsafe fn text_at(entity: Ptr, offset: usize) -> &'static CStr {
    unsafe { string(*entity.byte_add(offset).cast::<Text>()) }
}

pub(crate) unsafe fn name(entity: Ptr) -> &'static CStr {
    unsafe { string(*entity.byte_add(NAME).cast::<Text>()) }
}

pub(crate) unsafe fn angles(entity: Ptr) -> Vector {
    unsafe { *entity.byte_add(ANGLES).cast::<Vector>() }
}

pub(crate) unsafe fn model(entity: Ptr) -> &'static CStr {
    unsafe { string(*entity.byte_add(MODEL).cast::<Text>()) }
}

pub(crate) unsafe fn map() -> &'static CStr {
    let Some(base) = server() else { return c"" };
    unsafe {
        let globals = *((base + GLOBALS) as *const Ptr);
        if globals.is_null() {
            return c"";
        }
        string(*globals.byte_add(MAP_NAME).cast::<Text>())
    }
}

pub(crate) unsafe fn flags(entity: Ptr) -> i32 {
    unsafe { *entity.byte_add(FLAGS).cast() }
}

pub(crate) unsafe fn origin(entity: Ptr) -> Vector {
    if unsafe { *entity.byte_add(ENTITY_FLAGS).cast::<u32>() } & ORIGIN_DIRTY != 0
        && let Some(base) = server()
    {
        type Calculate = unsafe extern "thiscall" fn(Ptr);
        let calculate: Calculate = unsafe { std::mem::transmute(base + CALC_ORIGIN) };
        unsafe { calculate(entity) };
    }
    unsafe { *entity.byte_add(ORIGIN).cast() }
}

// Where someone looks from, and which way.
pub(crate) unsafe fn eyes(player: Ptr) -> (Vector, Vector) {
    type Position = unsafe extern "thiscall" fn(Ptr, *mut Vector) -> *mut Vector;
    type Angles = unsafe extern "thiscall" fn(Ptr) -> *const Vector;
    let position: Position = unsafe { std::mem::transmute(method(player, EYE_POSITION)) };
    let angles: Angles = unsafe { std::mem::transmute(method(player, EYE_ANGLES)) };
    let mut eyes = [0.0; 3];
    unsafe { position(player, &mut eyes) };
    (eyes, unsafe { *angles(player) })
}

// A place as something in the world has it, which may itself move and turn.
pub(crate) unsafe fn seen_from(entity: Ptr, at: Vector) -> Vector {
    let from = unsafe { origin(entity) };
    let yaw = unsafe { *entity.byte_add(ANGLES + 4).cast::<f32>() };
    turned_back(std::array::from_fn(|i| at[i] - from[i]), yaw)
}

fn turned_back([x, y, z]: Vector, yaw: f32) -> Vector {
    let (s, c) = yaw.to_radians().sin_cos();
    [x * c + y * s, y * c - x * s, z]
}

// Sweeps the player's own hull. None when it starts inside something solid.
pub(crate) unsafe fn sweep(entity: Ptr, from: &Vector, to: &Vector) -> Option<Vector> {
    type Trace = unsafe extern "C" fn(Ptr, *const Vector, *const Vector, u32, *mut [u32; 64]);
    let trace: Trace = unsafe { std::mem::transmute(server()? + TRACE_ENTITY) };
    let mut result = [0u32; 64];
    unsafe { trace(entity, from, to, PLAYER_SOLID, &raw mut result) };
    let start_solid = result[13] >> 24 != 0;
    (!start_solid).then(|| [result[3], result[4], result[5]].map(f32::from_bits))
}

// Runs a console command on the next engine frame. Needs a trailing newline.
pub(crate) fn queue(command: &CStr) {
    type Command = unsafe extern "thiscall" fn(Ptr, Text);
    let Some(base) = server() else { return };
    unsafe {
        let engine = *((base + ENGINE_SERVER) as *const Ptr);
        if !engine.is_null() {
            let run: Command = std::mem::transmute(method(engine, 0x98 / 4));
            run(engine, command.as_ptr());
        }
    }
}
