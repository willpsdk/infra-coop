//! Keeps the campaign's own logic working with several players in the level. It was
//! made for one: `!player` is always the host, and a trigger or an area portal
//! assumes that nobody stays behind on the other side.

use super::player::{self, HOST};
use super::{Edit, button, cameras, held, lost, reading, ride, seat, signal, together};
use crate::{Ptr, Text, console::log, session};
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

// server.dll 6905.
const TELEPORT: usize = 0x001D_3370;
const TELEPORT_ENTITY: usize = 0x001D_3390;
const TELEPORT_BACK: usize = 0x001D_33B0;
const START_TOUCH: usize = 0x0023_3D00;
const END_TOUCH: usize = 0x0023_17A0;
const PORTAL_CLOSE: usize = 0x0013_1F10;
const PORTAL_TOGGLE: usize = 0x0013_1F70;
const PORTAL_OPEN: usize = 0x0013_1F40;
const ENTER_AT_ONCE: usize = 0x0024_D100;
const COUNT: usize = 0x0028_04F0;
const UNCOUNT: usize = 0x0022_CD20;
const UPGRADE_LIGHT: usize = 0x002A_2170;
const LIGHT_UPGRADED: usize = 0x18A4;
// typedescription_t::inputFunc
const INPUT: usize = 0x18;
// CBaseEntity::m_target
const TARGET: usize = 0xB4;
// CBaseTrigger::m_hTouchingEntities, and the action lists of two outputs.
const TOUCHING: usize = 0x474;
const TOUCHING_COUNT: usize = 0x480;
const ON_START_TOUCH: usize = 0x3E4 + 0x14;
const ON_END_TOUCH: usize = 0x414 + 0x14;

static TELEPORT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ENTITY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static BACK_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ENTER_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static START_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static END_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CLOSE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static TURN_ON_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static TOGGLE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static COUNT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static UNCOUNT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

// What a map wanted to do to the player before there was one.
#[derive(Clone, Copy)]
enum Wish {
    Sit(u32),
    Watch(u32),
    Count(u32),
    Uncount(u32),
}

// The host chose to skip the meeting at the start.
static SKIP: AtomicBool = AtomicBool::new(false);

static WISHES: Mutex<Vec<Wish>> = Mutex::new(Vec::new());

type Touch = unsafe extern "thiscall" fn(Ptr, Ptr);
// inputdata_t starts with the activator and the caller.
type Input = unsafe extern "thiscall" fn(Ptr, *mut Ptr);

pub(super) const EDITS: &[Edit] = &[
    // CPointTeleport's inputs
    Edit::hook(
        0x006C_302C + INPUT,
        TELEPORT,
        || teleport as *const () as usize,
        &TELEPORT_ORIGINAL,
    ),
    Edit::hook(
        0x006C_3068 + INPUT,
        TELEPORT_ENTITY,
        || teleport_entity as *const () as usize,
        &ENTITY_ORIGINAL,
    ),
    Edit::hook(
        0x006C_30A4 + INPUT,
        TELEPORT_BACK,
        || teleport_back as *const () as usize,
        &BACK_ORIGINAL,
    ),
    // Vehicles seat the player for a script only when a single one can join.
    Edit::bytes(0x0024_D0A3, &[0x7F, 0x46], &[0x90, 0x90]),
    Edit::bytes(0x0024_D137, &[0x7F, 0x5C], &[0x90, 0x90]),
    Edit::bytes(0x0028_8CC3, &[0x7F, 0x46], &[0x90, 0x90]),
    Edit::bytes(0x0028_8D4A, &[0x7F, 0x28], &[0x90, 0x90]),
    Edit::bytes(0x0028_F6B3, &[0x7F, 0x4D], &[0x90, 0x90]),
    Edit::hook(
        0x006D_8C58 + INPUT,
        ENTER_AT_ONCE,
        || enter_at_once as *const () as usize,
        &ENTER_ORIGINAL,
    ),
    // Trigger and Untrigger of the repairs, mistakes and water meters that the
    // game counts. The count speaks to the player, who has to be there.
    Edit::hook(
        0x006E_A2C8,
        COUNT,
        || count as *const () as usize,
        &COUNT_ORIGINAL,
    ),
    Edit::hook(
        0x006E_A304,
        UNCOUNT,
        || uncount as *const () as usize,
        &UNCOUNT_ORIGINAL,
    ),
    // CTriggerMultiple
    Edit::hook(
        0x0059_6514,
        START_TOUCH,
        || start_touch as *const () as usize,
        &START_ORIGINAL,
    ),
    Edit::hook(
        0x0059_651C,
        END_TOUCH,
        || end_touch as *const () as usize,
        &END_ORIGINAL,
    ),
    // CAreaPortal's inputs Close, Toggle and TurnOn, which also closes
    Edit::hook(
        0x006A_28E0 + INPUT,
        PORTAL_CLOSE,
        || portal_close as *const () as usize,
        &CLOSE_ORIGINAL,
    ),
    Edit::hook(
        0x006A_291C + INPUT,
        PORTAL_TOGGLE,
        || portal_toggle as *const () as usize,
        &TOGGLE_ORIGINAL,
    ),
    Edit::hook(
        0x006A_2958 + INPUT,
        PORTAL_CLOSE,
        || portal_close as *const () as usize,
        &TURN_ON_ORIGINAL,
    ),
];

pub(crate) fn begin() {
    ride::begin();
    together::begin();
    seat::begin();
    lost::begin();
    SKIP.store(false, Ordering::Release);
    if let Ok(mut wishes) = WISHES.lock() {
        wishes.clear();
    }
}

// A map acts on the player as soon as it starts, but the host of a co-op game
// comes in a moment later. True if the wish has to wait for them.
unsafe fn too_early(wish: Wish) -> bool {
    let early = session::coop_active() && unsafe { player::connected(HOST) }.is_none();
    if early && let Ok(mut wishes) = WISHES.lock() {
        wishes.push(wish);
    }
    early
}

pub(super) unsafe fn camera_too_early(camera: Ptr) -> bool {
    unsafe { too_early(Wish::Watch(player::handle(camera))) }
}

unsafe extern "thiscall" fn enter_at_once(this: Ptr, data: *mut Ptr) {
    if unsafe { too_early(Wish::Sit(player::handle(this))) } {
        return;
    }
    let run: Input = unsafe { std::mem::transmute(ENTER_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { run(this, data) };
}

unsafe extern "thiscall" fn count(this: Ptr, data: *mut Ptr) {
    if unsafe { too_early(Wish::Count(player::handle(this))) } {
        return;
    }
    let run: Input = unsafe { std::mem::transmute(COUNT_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { run(this, data) };
}

unsafe extern "thiscall" fn uncount(this: Ptr, data: *mut Ptr) {
    if unsafe { too_early(Wish::Uncount(player::handle(this))) } {
        return;
    }
    let run: Input = unsafe { std::mem::transmute(UNCOUNT_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { run(this, data) };
}

pub(super) unsafe fn sit(vehicle: Ptr, player: Ptr) {
    let mut data = [std::ptr::null_mut(); 12];
    data[0] = player;
    unsafe { enter_at_once(vehicle, data.as_mut_ptr()) };
}

pub(super) fn skip_intro() {
    SKIP.store(true, Ordering::Release);
}

// The game does this with a console command that needs cheats in co-op. As with
// that, someone has to do it: the end of the meeting crashes without anyone.
unsafe fn leave_meeting(host: Ptr) {
    let Some(base) = player::server() else { return };
    let leaves = unsafe { held::entities(base) }.into_iter().find(|&entity| {
        unsafe { player::name(entity) }
            .to_bytes()
            .eq_ignore_ascii_case(b"player_leaves")
    });
    if let Some(leaves) = leaves {
        unsafe { reading::tell(leaves, c"Trigger", host) };
        log("story: the host skips the meeting");
    }
}

unsafe fn grant_wishes(host: Ptr) {
    let wishes = WISHES
        .lock()
        .map(|mut wishes| std::mem::take(&mut *wishes))
        .unwrap_or_default();
    for wish in wishes {
        match wish {
            Wish::Sit(vehicle) => {
                if let Some(vehicle) = unsafe { player::from_handle(vehicle) } {
                    unsafe { sit(vehicle, host) };
                    log("story: the host takes their seat");
                }
            }
            Wish::Watch(camera) => {
                if let Some(camera) = unsafe { player::from_handle(camera) } {
                    unsafe { cameras::enable(camera) };
                    log("story: the opening scene starts");
                }
            }
            Wish::Count(target) => {
                if let Some(target) = unsafe { player::from_handle(target) } {
                    unsafe { reading::tell(target, c"Trigger", host) };
                    log("story: something counts from the start");
                }
            }
            Wish::Uncount(target) => {
                if let Some(target) = unsafe { player::from_handle(target) } {
                    unsafe { reading::tell(target, c"Untrigger", host) };
                }
            }
        }
    }
}

fn everyone() -> impl Iterator<Item = Ptr> {
    unsafe { player::everyone() }.map(|(_, player)| player)
}

// `!player` moves whoever set the teleport off, or everyone when the story did.
unsafe fn move_players(this: Ptr, data: *mut Ptr, original: &AtomicUsize) {
    let run: Input = unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    let target = unsafe { this.byte_add(TARGET).cast::<Text>() };
    let name = unsafe { *target };
    if !session::coop_active()
        || name.is_null()
        || !unsafe { CStr::from_ptr(name) }
            .to_bytes()
            .eq_ignore_ascii_case(b"!player")
    {
        return unsafe { run(this, data) };
    }
    let activator = unsafe { *data };
    let alone = unsafe { player::slot_of_entity(activator) } != 0;
    unsafe { *target = c"!activator".as_ptr() };
    for player in everyone().filter(|&p| !alone || p == activator) {
        unsafe {
            *data = player;
            run(this, data);
        }
    }
    unsafe {
        *data = activator;
        *target = name;
    }
}

unsafe extern "thiscall" fn teleport(this: Ptr, data: *mut Ptr) {
    unsafe { move_players(this, data, &TELEPORT_ORIGINAL) };
}

// Takes its target from the input, not from the entity.
unsafe extern "thiscall" fn teleport_entity(this: Ptr, data: *mut Ptr) {
    let run: Input = unsafe { std::mem::transmute(ENTITY_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { run(this, data) };
}

unsafe extern "thiscall" fn teleport_back(this: Ptr, data: *mut Ptr) {
    unsafe { move_players(this, data, &BACK_ORIGINAL) };
}

// Whether another player stands in this trigger too.
unsafe fn partner_inside(trigger: Ptr, entity: Ptr) -> bool {
    if !session::coop_active() || unsafe { player::slot_of_entity(entity) } == 0 {
        return false;
    }
    let count = unsafe { *trigger.byte_add(TOUCHING_COUNT).cast::<i32>() };
    let list = unsafe { *trigger.byte_add(TOUCHING).cast::<*const u32>() };
    let Ok(count) = usize::try_from(count) else {
        return false;
    };
    if list.is_null() {
        return false;
    }
    let inside = unsafe { std::slice::from_raw_parts(list, count) };
    everyone()
        .filter(|&p| p != entity && unsafe { player::alive(p) })
        .any(|p| inside.contains(&unsafe { player::handle(p) }))
}

// They count as one: a trigger reports the first to enter and the last to
// leave. Otherwise the next would restart what the first set off, and one
// leaving would end it for the others.
unsafe fn touch(trigger: Ptr, entity: Ptr, output: usize, original: &AtomicUsize) {
    let run: Touch = unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    if !unsafe { partner_inside(trigger, entity) } {
        return unsafe { run(trigger, entity) };
    }
    let actions = unsafe { trigger.byte_add(output).cast::<Ptr>() };
    unsafe {
        let kept = std::ptr::replace(actions, std::ptr::null_mut());
        run(trigger, entity);
        *actions = kept;
    }
}

unsafe extern "thiscall" fn start_touch(trigger: Ptr, entity: Ptr) {
    unsafe { touch(trigger, entity, ON_START_TOUCH, &START_ORIGINAL) };
}

unsafe extern "thiscall" fn end_touch(trigger: Ptr, entity: Ptr) {
    unsafe { touch(trigger, entity, ON_END_TOUCH, &END_ORIGINAL) };
}

// Maps close the area portal behind the player to save drawing. The other player
// would see a hole in the world there. Doors do not go through these inputs.
unsafe extern "thiscall" fn portal_close(this: Ptr, data: *mut Ptr) {
    if !session::coop_active() {
        let run: Input = unsafe { std::mem::transmute(CLOSE_ORIGINAL.load(Ordering::Acquire)) };
        unsafe { run(this, data) };
    }
}

unsafe extern "thiscall" fn portal_toggle(this: Ptr, data: *mut Ptr) {
    let Some(base) = player::server() else { return };
    let run = if session::coop_active() {
        base + PORTAL_OPEN
    } else {
        TOGGLE_ORIGINAL.load(Ordering::Acquire)
    };
    let run: Input = unsafe { std::mem::transmute(run) };
    unsafe { run(this, data) };
}

pub(crate) fn frame() {
    unsafe { button::frame() };
    if !session::coop_active() {
        return;
    }
    let Some(host) = (unsafe { player::connected(HOST) }) else {
        return;
    };
    unsafe { grant_wishes(host) };
    if SKIP.swap(false, Ordering::AcqRel) {
        unsafe { leave_meeting(host) };
    }
    unsafe { ride::frame(host) };
    unsafe { together::frame() };
    unsafe { signal::frame() };
    for player in everyone() {
        unsafe { upgrade_light(player) };
    }
    let guests: Vec<_> = unsafe { player::others(HOST) }.collect();
    for &(slot, guest) in &guests {
        unsafe { seat::frame(host, slot, guest) };
    }
    if !guests.is_empty() {
        unsafe { cameras::frame(host) };
    }
}

// From chapter 9 on every map upgrades the flashlight of `!player` as it starts.
// In co-op that comes before anyone is in, so nobody would ever get it.
fn has_strong_light(map: &[u8]) -> bool {
    [
        &b"infra_c9_"[..],
        b"infra_c10_",
        b"infra_c11_",
        b"infra_ee_city_gates",
    ]
    .iter()
    .any(|start| {
        map.get(..start.len())
            .is_some_and(|m| m.eq_ignore_ascii_case(start))
    })
}

unsafe fn upgrade_light(player: Ptr) {
    if unsafe { *player.byte_add(LIGHT_UPGRADED).cast::<bool>() }
        || !has_strong_light(unsafe { player::map() }.to_bytes())
    {
        return;
    }
    let Some(base) = player::server() else { return };
    type Upgrade = unsafe extern "thiscall" fn(Ptr);
    let upgrade: Upgrade = unsafe { std::mem::transmute(base + UPGRADE_LIGHT) };
    unsafe { upgrade(player) };
    log("story: flashlight upgraded");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flashlight_is_upgraded_from_chapter_nine_on() {
        assert!(has_strong_light(b"infra_c9_m1_rails"));
        assert!(has_strong_light(b"INFRA_c10_m1_NPP"));
        assert!(!has_strong_light(b"infra_c1_m1_office"));
        assert!(!has_strong_light(b"infra_c8_m8_officeblackout"));
        assert!(!has_strong_light(b""));
    }
}
