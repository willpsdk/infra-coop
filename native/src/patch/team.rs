use super::lost::{self, Lost};
use super::{Edit, cameras, spawns};
use crate::patch::player::{self, HOST, PLAYERS, Vector};
use crate::{Ptr, Text, checkpoint, command::method, console::log, session};
use std::collections::VecDeque;
use std::ffi::CString;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// server.dll 6905.
const SPAWN: usize = 0x002A_10D0;
const SPAWN_SPOT: usize = 0x0014_ED00;
const IN_TRANSITION: usize = 0x0023_4C00;
const FIND_LANDMARK: usize = 0x0022_D5E0;
const CHANGE_NOW: usize = 0x0023_8FE0;
// CBaseEntity::m_hGroundEntity
const GROUND: usize = 0x158;
const ABS_VELOCITY: usize = 0x16C;
const VELOCITY: usize = 0x1E4;
const FALLING: usize = 0x918;
const AMMO: usize = 0x750;
const SET_LOCAL_ANGLES: usize = 0x000B_E420;
const SNAP_EYE_ANGLES: usize = 0x001A_E890;
const AMMO_TYPES: usize = 32;
// Whole D and AA batteries, derived from the ammo counts.
const BATTERIES: usize = 0x1850;

// engine.dll 6905.
const CHANGE_LEVEL: usize = 0x0013_1240;
const AUTOSAVE: usize = 0x0019_25E0;
const DANGEROUS: usize = 0x0019_2650;
const SAFE: usize = 0x0018_E0E0;

const ON_GROUND: i32 = 1;
const DUCKING: i32 = 2;
const PLAYER_HEIGHT: f32 = 73.0;
// A team that dies again this soon after reloading is stuck with a bad save.
const DOOMED: Duration = Duration::from_secs(10);
const DOOMED_LIMIT: u32 = 2;

// A player's hull is 32 units wide. Lifts have no room to spare.
const APART: f32 = 33.0;
const AROUND: [(f32, f32); 8] = [
    (-1.0, 0.0),
    (1.0, 0.0),
    (0.0, -1.0),
    (0.0, 1.0),
    (-1.0, -1.0),
    (1.0, -1.0),
    (-1.0, 1.0),
    (1.0, 1.0),
];

const SAMPLE: Duration = Duration::from_millis(250);
const SAVE_GAP: Duration = Duration::from_secs(5);
const WIPE_DELAY: Duration = Duration::from_millis(1500);
const START_ALONE: Duration = Duration::from_secs(15);
const START_TOGETHER: Duration = Duration::from_secs(3);

static SPAWN_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SPOT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SERVER_COLLIDE: AtomicUsize = AtomicUsize::new(0);
static CLIENT_COLLIDE: AtomicUsize = AtomicUsize::new(0);
static CHANGE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CHANGE_NOW_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static AUTOSAVE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static DANGEROUS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SAFE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Spawn = unsafe extern "thiscall" fn(Ptr);
type SpawnSpot = unsafe extern "thiscall" fn(Ptr, Ptr) -> Ptr;
type Collide = unsafe extern "thiscall" fn(Ptr, i32, i32) -> bool;
type Change = unsafe extern "thiscall" fn(Ptr, Text, Text);
type ChangeNow = unsafe extern "thiscall" fn(Ptr, Ptr);
type Console = unsafe extern "C" fn(Ptr);
type InTransition = unsafe extern "C" fn(Ptr, Text) -> i32;
type FindLandmark = unsafe extern "C" fn(Text) -> Ptr;

pub(super) const SERVER_EDITS: &[Edit] = &[
    // CChangeLevel::ChangeLevelNow gives an exit up for good when the player who
    // set it off stands outside its volume, or the host cannot see the landmark.
    // With two that is easily the case, and `gather` puts them in place anyway.
    Edit::bytes(0x0023_90B3, &[0x75, 0x17], &[0xEB, 0x17]),
    Edit::bytes(0x0023_915A, &[0x75, 0x18], &[0xEB, 0x18]),
    // Both calls of CChangeLevel::ChangeLevelNow, at once and after a fade.
    Edit::call(
        0x0023_9492,
        CHANGE_NOW,
        || change_now as *const () as usize,
        &CHANGE_NOW_ORIGINAL,
    ),
    Edit::call(
        0x0023_9BAE,
        CHANGE_NOW,
        || change_now as *const () as usize,
        &CHANGE_NOW_ORIGINAL,
    ),
    Edit::hook(
        0x005B_F2E4,
        SPAWN,
        || spawn as *const () as usize,
        &SPAWN_ORIGINAL,
    ),
    Edit::hook(
        0x005C_74C4,
        SPAWN_SPOT,
        || spawn_spot as *const () as usize,
        &SPOT_ORIGINAL,
    ),
    Edit::hook(
        0x005C_7408,
        0x0032_E930,
        || server_collide as *const () as usize,
        &SERVER_COLLIDE,
    ),
];

pub(super) const CLIENT_EDITS: &[Edit] = &[Edit::hook(
    0x004E_94E0,
    0x0020_D760,
    || client_collide as *const () as usize,
    &CLIENT_COLLIDE,
)];

pub(super) const ENGINE_EDITS: &[Edit] = &[
    Edit::hook(
        0x0035_36E8,
        CHANGE_LEVEL,
        || change_level as *const () as usize,
        &CHANGE_ORIGINAL,
    ),
    // Callbacks of the three autosave console commands.
    Edit::hook(
        0x0067_5858,
        AUTOSAVE,
        || autosave as *const () as usize,
        &AUTOSAVE_ORIGINAL,
    ),
    Edit::hook(
        0x0067_58A0,
        DANGEROUS,
        || dangerous as *const () as usize,
        &DANGEROUS_ORIGINAL,
    ),
    Edit::hook(
        0x0067_56E4,
        SAFE,
        || safe as *const () as usize,
        &SAFE_ORIGINAL,
    ),
];

struct Team {
    // Places where each player recently stood upright, newest last.
    trails: [VecDeque<Vector>; PLAYERS],
    sampled: Option<Instant>,
    save: bool,
    saved: Option<Instant>,
    // First moment the host, and someone else as well, were in the map.
    host_in: Option<Instant>,
    both_in: Option<Instant>,
    started: bool,
    wiped: Option<Instant>,
    // Set while a wipe is being left alone instead of reloaded.
    stuck: bool,
    restored: bool,
}

// How many wipes in a row came right after a reload. Lives outside `Team`, which
// every level start resets.
static DOOMS: AtomicU32 = AtomicU32::new(0);

fn is_doomed(dooms: &AtomicU32, played: Option<Duration>) -> bool {
    if played.is_none_or(|played| played >= DOOMED) {
        dooms.store(0, Ordering::Release);
        return false;
    }
    let doomed = dooms.fetch_add(1, Ordering::AcqRel) + 1 >= DOOMED_LIMIT;
    if doomed {
        dooms.store(0, Ordering::Release);
    }
    doomed
}

static TEAM: Mutex<Team> = Mutex::new(Team {
    trails: [const { VecDeque::new() }; PLAYERS],
    sampled: None,
    save: false,
    saved: None,
    host_in: None,
    both_in: None,
    started: false,
    wiped: None,
    stuck: false,
    restored: false,
});

// A new map is starting. A restored one already is the checkpoint.
pub(crate) fn begin(restored: bool) {
    player::forget_hold();
    if let Ok(mut team) = TEAM.lock() {
        *team = Team {
            trails: [const { VecDeque::new() }; PLAYERS],
            sampled: None,
            save: false,
            saved: None,
            host_in: None,
            both_in: None,
            started: restored,
            wiped: None,
            stuck: false,
            restored,
        };
    }
}

pub(super) fn distance(a: &Vector, b: &Vector) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

fn clear_of(a: &Vector, b: &Vector) -> bool {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) >= APART || (a[2] - b[2]).abs() >= PLAYER_HEIGHT
}

fn trail(slot: usize) -> Vec<Vector> {
    TEAM.lock()
        .map(|team| team.trails[slot - 1].iter().rev().copied().collect())
        .unwrap_or_default()
}

// Rules out ledges, and the shaft a lift has left since someone stood there.
unsafe fn has_floor(probe: Ptr, at: &Vector) -> bool {
    let from = [at[0], at[1], at[2] + 1.0];
    let down = [at[0], at[1], at[2] - 24.0];
    unsafe { player::sweep(probe, &from, &down) }.is_some_and(|end| end[2] > down[2] + 0.5)
}

// Players walk through each other, so nobody blocks a door, a ladder or a lift,
// or gets stuck inside the other after a respawn.
fn both_players(a: i32, b: i32) -> bool {
    // COLLISION_GROUP_PLAYER and COLLISION_GROUP_PLAYER_MOVEMENT
    [a, b].iter().all(|group| matches!(group, 5 | 8))
}

unsafe extern "thiscall" fn server_collide(rules: Ptr, a: i32, b: i32) -> bool {
    let original: Collide = unsafe { std::mem::transmute(SERVER_COLLIDE.load(Ordering::Acquire)) };
    !both_players(a, b) && unsafe { original(rules, a, b) }
}

unsafe extern "thiscall" fn client_collide(rules: Ptr, a: i32, b: i32) -> bool {
    let original: Collide = unsafe { std::mem::transmute(CLIENT_COLLIDE.load(Ordering::Acquire)) };
    !both_players(a, b) && unsafe { original(rules, a, b) }
}

// Places around a point with a floor and no wall in between, by distance.
unsafe fn around(probe: Ptr, to: &Vector, reaches: &[f32]) -> Vec<Vector> {
    reaches
        .iter()
        .flat_map(|reach| AROUND.map(|(x, y)| [to[0] + reach * x, to[1] + reach * y, to[2] + 2.0]))
        .filter(|p| {
            unsafe { player::sweep(probe, p, to) }.is_some_and(|end| distance(&end, to) < 48.0)
                && unsafe { has_floor(probe, p) }
        })
        .collect()
}

// Where something lies for a player who looks along `yaw`: 0 to the side, 1 in
// front and 2 behind.
fn side(yaw: f32, x: f32, y: f32) -> u8 {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let ahead = (x * cos + y * sin) / x.hypot(y).max(1.0);
    if ahead < -0.5 {
        2
    } else {
        u8::from(ahead > 0.5)
    }
}

// After a cutscene, which leaves all players in one place. Where they came from
// may be behind a door by now, so only the space around the other counts, and
// that behind them last.
pub(super) unsafe fn stand_beside(entity: Ptr, anchor: Ptr) {
    let Some(base) = player::server() else { return };
    let set: player::SetVector = unsafe { std::mem::transmute(base + player::SET_LOCAL_ORIGIN) };
    let to = unsafe { player::origin(anchor) };
    let mut free = unsafe { around(entity, &to, &[45.0, APART]) };
    let yaw = unsafe { player::angles(anchor) }[1];
    let side = |spot: &Vector| side(yaw, spot[0] - to[0], spot[1] - to[1]);
    free.sort_by_key(side);
    // Several guests spread out over what is not behind it.
    let good = free.iter().filter(|spot| side(spot) < 2).count().max(1);
    let guest = unsafe { player::slot_of_entity(entity) }.saturating_sub(HOST + 1);
    let spot = free.get(guest % good).copied().unwrap_or(to);
    unsafe { set(entity, &spot) };
}

// Players pass through each other, so both fit in one place. Only someone who
// crouches may have no room above them.
unsafe fn has_room(probe: Ptr, anchor: Ptr) -> bool {
    let [x, y, z] = unsafe { player::origin(anchor) };
    let above = [x, y, z + 2.0];
    let crouches = unsafe { player::flags(anchor) } & DUCKING != 0;
    !crouches || unsafe { player::sweep(probe, &above, &above) }.is_some()
}

// Free places next to a player: where they just walked, or failing that around
// them. `probe` lends its hull and is itself no obstacle.
unsafe fn spots(probe: Ptr, anchor: Ptr) -> Vec<Vector> {
    let to = unsafe { player::origin(anchor) };
    let slot = unsafe { player::slot_of_entity(anchor) };
    let mut spots: Vec<Vector> = trail(slot)
        .into_iter()
        .filter(|p| clear_of(p, &to) && distance(p, &to) < 600.0)
        // Not the platform that a lift has left.
        .filter(|p| (p[2] - to[2]).abs() < PLAYER_HEIGHT)
        .filter(|p| unsafe { has_floor(probe, p) })
        .take(8)
        .collect();
    spots.extend(unsafe { around(probe, &to, &[70.0, 45.0, APART]) });
    spots.push(to);
    spots
}

unsafe fn place(entity: Ptr, anchor: Ptr, accept: impl Fn() -> bool) -> bool {
    let Some(base) = player::server() else {
        return false;
    };
    // Teleport() is undone within a few frames here, setting the origin is not.
    let set: player::SetVector = unsafe { std::mem::transmute(base + player::SET_LOCAL_ORIGIN) };
    let from = unsafe { player::origin(entity) };
    let found = unsafe { spots(entity, anchor) }.into_iter().any(|spot| {
        unsafe { set(entity, &spot) };
        accept()
    });
    if !found {
        unsafe { set(entity, &from) };
    }
    found
}

pub(super) unsafe fn join(entity: Ptr, anchor: Ptr) -> bool {
    let Some(base) = player::server() else {
        return false;
    };
    let mut spots = unsafe { spots(entity, anchor) };
    if !unsafe { has_room(entity, anchor) } {
        spots.pop();
    }
    let Some(spot) = spots.first() else {
        return false;
    };
    let set: player::SetVector = unsafe { std::mem::transmute(base + player::SET_LOCAL_ORIGIN) };
    unsafe {
        entity
            .byte_add(ABS_VELOCITY)
            .cast::<Vector>()
            .write([0.0; 3]);
        entity.byte_add(VELOCITY).cast::<Vector>().write([0.0; 3]);
        entity.byte_add(FALLING).cast::<f32>().write(0.0);
        set(entity, spot);
    }
    true
}

// Someone alive to appear beside, the host if possible.
unsafe fn partner(entity: Ptr) -> Option<Ptr> {
    let slot = unsafe { player::slot_of_entity(entity) };
    if slot == 0 {
        return None;
    }
    unsafe { player::others(slot) }
        .map(|(_, other)| other)
        .find(|&other| unsafe { player::alive(other) })
}

// A player without an entity in the save has joined.
pub(super) fn welcome() {
    request_save();
}

// Decides where a new or respawning player appears. The stock choice is the start
// of the map, or on top of whoever stands there. Once the first lift has moved
// that is the shaft, where the player cannot reach the items they spawn with.
unsafe extern "thiscall" fn spawn_spot(rules: Ptr, this: Ptr) -> Ptr {
    let original: SpawnSpot = unsafe { std::mem::transmute(SPOT_ORIGINAL.load(Ordering::Acquire)) };
    let stock = unsafe { original(rules, this) };
    if session::coop_active()
        && let Some(base) = player::server()
        && let Some(start) = spawns::of(unsafe { player::slot_of_entity(this) })
    {
        unsafe { start_at(base, start, this) };
    } else if session::coop_active()
        && let Some(base) = player::server()
        && let Some(other) = unsafe { partner(this) }
    {
        let set: player::SetVector =
            unsafe { std::mem::transmute(base + player::SET_LOCAL_ORIGIN) };
        let spot = if unsafe { has_room(other, other) } {
            unsafe { player::origin(other) }
        } else {
            unsafe { spots(other, other)[0] }
        };
        unsafe { set(this, &spot) };
        log("team: spawned where the other player is");
    }
    stock
}

// The map's own place for this player: position, body and view, as the game sets
// them for its own start.
unsafe fn start_at(base: usize, ([x, y, z], angles): spawns::Start, this: Ptr) {
    for (function, value) in [
        (player::SET_LOCAL_ORIGIN, [x, y, z + 1.0]),
        (SET_LOCAL_ANGLES, angles),
        (SNAP_EYE_ANGLES, angles),
    ] {
        let set: player::SetVector = unsafe { std::mem::transmute(base + function) };
        unsafe { set(this, &value) };
    }
    log("team: spawned at the map's start for this player");
}

unsafe extern "thiscall" fn spawn(this: Ptr) {
    let original: Spawn = unsafe { std::mem::transmute(SPAWN_ORIGINAL.load(Ordering::Acquire)) };
    if !session::coop_active()
        || unsafe { player::slot_of_entity(this) } == 0
        || unsafe { player::alive(this) }
    {
        return unsafe { original(this) };
    }

    // The stock respawn adds the campaign's battery count on top of the
    // player's own, and both players share that one number.
    let ammo = unsafe { this.byte_add(AMMO).cast::<[i32; AMMO_TYPES]>() };
    let cells = unsafe { this.byte_add(BATTERIES).cast::<[i32; 2]>() };
    let before = unsafe { (ammo.read(), cells.read()) };
    unsafe {
        original(this);
        ammo.write(before.0);
        cells.write(before.1);
    }
}

// Who set off the level change that is under way.
static LEADER: AtomicU32 = AtomicU32::new(u32::MAX);

unsafe extern "thiscall" fn change_now(this: Ptr, activator: Ptr) {
    let original: ChangeNow =
        unsafe { std::mem::transmute(CHANGE_NOW_ORIGINAL.load(Ordering::Acquire)) };
    if session::coop_active() && unsafe { player::slot_of_entity(activator) } != 0 {
        LEADER.store(unsafe { player::handle(activator) }, Ordering::Release);
    }
    unsafe { original(this, activator) };
    LEADER.store(u32::MAX, Ordering::Release);
}

// Stands on something other than the world, such as a lift.
unsafe fn rides(player: Ptr) -> bool {
    let ground = unsafe { *player.byte_add(GROUND).cast::<u32>() };
    ground & 0xFFFF != 0 && unsafe { player::from_handle(ground) }.is_some()
}

unsafe extern "thiscall" fn change_level(this: Ptr, map: Text, landmark: Text) {
    if session::coop_active() && !landmark.is_null() {
        unsafe { gather(landmark) };
        checkpoint::keep();
    }
    let original: Change = unsafe { std::mem::transmute(CHANGE_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(this, map, landmark) };
}

// Where the map's info_landmark for this level change is. Going by the name alone
// is not enough: most exits have a transition volume that is called the same.
unsafe fn landmark_origin(base: usize, landmark: Text) -> Option<Vector> {
    let find: FindLandmark = unsafe { std::mem::transmute(base + FIND_LANDMARK) };
    let entity = unsafe { find(landmark) };
    (!entity.is_null()).then(|| unsafe { player::origin(entity) })
}

// The next map places everyone by their offset from the landmark. Someone far
// from the exit would arrive inside a wall or under the world, or on top of the
// shaft that the other went down. So whoever set it off, or else is nearest to
// it, brings the others to their own place. The map's transition volume cannot be
// relied on for this: some exits have none, and then it accepts everyone.
unsafe fn gather(landmark: Text) {
    let Some(base) = player::server() else { return };
    let check: InTransition = unsafe { std::mem::transmute(base + IN_TRANSITION) };
    let inside = |entity: Ptr| unsafe { check(entity, landmark) } != 0;
    let Some(exit) = (unsafe { landmark_origin(base, landmark) }) else {
        return;
    };
    let players: [_; PLAYERS] = std::array::from_fn(|i| unsafe { player::in_slot(HOST + i) });
    let away = |p: Ptr| distance(&unsafe { player::origin(p) }, &exit);
    let alive = |&p: &Ptr| unsafe { player::alive(p) };
    let first = unsafe { player::from_handle(LEADER.load(Ordering::Acquire)) }.filter(alive);
    let nearest = || {
        let rank = |p: Ptr| (!inside(p), !unsafe { rides(p) });
        players
            .into_iter()
            .flatten()
            .filter(alive)
            .min_by(|&a, &b| rank(a).cmp(&rank(b)).then(away(a).total_cmp(&away(b))))
    };
    let Some(leader) = first.or_else(nearest) else {
        return;
    };
    for other in players.into_iter().flatten().filter(|&p| p != leader) {
        if !unsafe { player::alive(other) } {
            let respawn: Spawn = unsafe { std::mem::transmute(method(other, 0x60 / 4)) };
            unsafe { respawn(other) };
        }
        let moved = if unsafe { has_room(other, leader) } {
            let set: player::SetVector =
                unsafe { std::mem::transmute(base + player::SET_LOCAL_ORIGIN) };
            unsafe { set(other, &player::origin(leader)) };
            true
        } else {
            unsafe { place(other, leader, || !inside(leader) || inside(other)) }
        };
        log(if moved {
            "team: brought the other player along to the next map"
        } else {
            "team: no room for the other player at the map exit"
        });
    }
}

pub(super) fn request_save() {
    if let Ok(mut team) = TEAM.lock() {
        team.save = true;
    }
}

unsafe extern "C" fn autosave(args: Ptr) {
    if session::coop_active() {
        request_save();
    } else {
        let original: Console =
            unsafe { std::mem::transmute(AUTOSAVE_ORIGINAL.load(Ordering::Acquire)) };
        unsafe { original(args) };
    }
}

// The game follows up with autosavedangerousissafe once the danger is over.
unsafe extern "C" fn dangerous(args: Ptr) {
    if !session::coop_active() {
        let original: Console =
            unsafe { std::mem::transmute(DANGEROUS_ORIGINAL.load(Ordering::Acquire)) };
        unsafe { original(args) };
    }
}

unsafe extern "C" fn safe(args: Ptr) {
    if session::coop_active() {
        request_save();
    } else {
        let original: Console =
            unsafe { std::mem::transmute(SAFE_ORIGINAL.load(Ordering::Acquire)) };
        unsafe { original(args) };
    }
}

pub(crate) fn frame() {
    if !session::coop_active() {
        return;
    }
    let now = Instant::now();
    let players: [_; PLAYERS] = std::array::from_fn(|i| unsafe { player::connected(HOST + i) });

    // A restored guest whose client is still on its way must not come to harm.
    for (slot, player) in player::slots().zip(players).skip(1) {
        if player.is_none()
            && !player::is_held(slot)
            && let Some(guest) = unsafe { player::in_slot(slot) }
        {
            unsafe { player::hold(guest) };
        }
    }
    if players[HOST - 1].is_none() {
        return;
    }
    let all_alive = players
        .iter()
        .flatten()
        .all(|&p| unsafe { player::alive(p) });
    let lost = unsafe { lost::state() };
    let over = match lost {
        Lost::Now => true,
        Lost::UntilADeath => !all_alive,
        Lost::No => !players
            .iter()
            .flatten()
            .any(|&p| unsafe { player::alive(p) }),
    };

    let Ok(mut team) = TEAM.lock() else { return };
    if team.sampled.is_none_or(|t| now.duration_since(t) >= SAMPLE) {
        team.sampled = Some(now);
        for (trail, player) in team.trails.iter_mut().zip(players) {
            let Some(player) = player else { continue };
            let flags = unsafe { player::flags(player) };
            let at = unsafe { player::origin(player) };
            if flags & (ON_GROUND | DUCKING) == ON_GROUND
                && unsafe { player::alive(player) }
                && trail.back().is_none_or(|last| distance(last, &at) > 24.0)
            {
                if trail.len() == 32 {
                    trail.pop_front();
                }
                trail.push_back(at);
            }
        }
    }

    let host_in = *team.host_in.get_or_insert(now);
    if players[HOST..].iter().any(Option::is_some) {
        team.both_in.get_or_insert(now);
    }
    if !team.started
        && (now.duration_since(host_in) >= START_ALONE
            || team
                .both_in
                .is_some_and(|t| now.duration_since(t) >= START_TOGETHER))
    {
        team.started = true;
        team.save = true;
    }

    team.stuck &= over;
    if over && !team.stuck {
        team.wiped.get_or_insert(now);
    }
    if let Some(wiped) = team.wiped {
        if now.duration_since(wiped) < WIPE_DELAY {
            return;
        }
        team.wiped = None;
        team.save = false;
        if !checkpoint::ready() {
            team.stuck = true;
            drop(team);
            if lost == Lost::Now {
                unsafe { restart() };
            }
            return;
        }
        let since = team.both_in.or(team.host_in);
        let played = since
            .filter(|_| team.restored)
            .map(|since| wiped.duration_since(since));
        let doomed = is_doomed(&DOOMS, played);
        let back = doomed && checkpoint::go_back();
        team.stuck = doomed && !back && lost != Lost::Now;
        let stuck = team.stuck;
        drop(team);
        if stuck {
            log("team: the checkpoint keeps killing you, so it was not reloaded");
            return;
        }
        log(if back {
            "team: the checkpoint keeps killing you, loading the one before"
        } else {
            "team: loading the last checkpoint"
        });
        player::queue(c"mp_load\n");
        return;
    }

    // A checkpoint caught in mid-air can be a death sentence.
    let all_standing = players
        .iter()
        .flatten()
        .all(|&p| unsafe { player::flags(p) } & ON_GROUND != 0);
    if team.save
        && lost == Lost::No
        && all_alive
        && all_standing
        && !unsafe { cameras::running() }
        && team.saved.is_none_or(|t| now.duration_since(t) >= SAVE_GAP)
    {
        team.save = false;
        team.saved = Some(now);
        drop(team);
        player::queue(c"mp_save\n");
    }
}

unsafe fn restart() {
    let map = unsafe { player::map() }.to_string_lossy();
    if let Ok(command) = CString::new(format!("map {map}\n")) {
        log("team: no checkpoint yet, starting the level again");
        player::queue(&command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_door_behind_a_player_may_close() {
        assert_eq!(side(0.0, -45.0, 0.0), 2);
        assert_eq!(side(0.0, 45.0, 0.0), 1);
        assert_eq!(side(0.0, 0.0, 45.0), 0);
        assert_eq!(side(270.0, 0.0, 45.0), 2);
        assert_eq!(side(270.0, -45.0, 0.0), 0);
    }

    #[test]
    fn a_save_that_keeps_killing_is_not_reloaded_forever() {
        let dooms = AtomicU32::new(0);
        let played = |seconds| Some(Duration::from_secs(seconds));
        assert!(!is_doomed(&dooms, None));
        assert!(!is_doomed(&dooms, played(2)));
        assert!(is_doomed(&dooms, played(2)));
        assert!(!is_doomed(&dooms, played(2)));
        assert!(!is_doomed(&dooms, played(20)));
        assert!(!is_doomed(&dooms, played(2)));
    }
}
