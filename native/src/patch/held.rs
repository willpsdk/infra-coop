//! Props that show the others what someone has in their hands. They are
//! ordinary entities parented to the model's hand attachments, created by the
//! server and withheld from their owner.

use super::player::{self, HOST, PLAYERS};
use super::{Edit, outfit, radio};
use crate::talk::stage::Radio as Place;
use crate::{Ptr, Text, command::method, console::log};
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// server.dll 6905.
const CREATE: usize = 0x0016_E7E0;
const SPAWN: usize = 0x0023_D950;
const REMOVE: usize = 0x0024_0B80;
const SET_KEY: usize = 0x003F_5390;
const FIRST_ENTITY: usize = 0x003F_54B0;
const NEXT_ENTITY: usize = 0x003F_54C0;
const SET_PARENT: usize = 0x000B_FC60;
const SET_ATTACHMENT: usize = 0x000C_0600;
const SET_ORIGIN: usize = 0x000B_E2B0;
const SET_ANGLES: usize = 0x000B_E420;

// client.dll 6905: C_INFRACamera::ClientThink, C_BaseCombatWeapon::GetOwner.
const CAMERA_THINK: usize = 0x001A_E7B0;
const CLIENT_OWNER: usize = 0x0000_9720;
const CLIENT_LOCAL: usize = 0x19E8;
// The think interface sits this far into the weapon.
const THINKABLE: usize = 0x0C;

// C_BaseCombatWeapon::DrawModel, and how far its interface sits into the weapon.
const DRAW_WEAPON: usize = 0x0003_1BA0;
const DRAWABLE: usize = 0x04;

static THINK_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static DRAW_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

// The camera's think, and how the camera and the phone are drawn.
pub(super) const CLIENT_EDITS: &[Edit] = &[
    Edit::hook(
        0x004D_AEAC,
        CAMERA_THINK,
        || camera_think as *const () as usize,
        &THINK_ORIGINAL,
    ),
    Edit::hook(
        0x004D_AF20,
        DRAW_WEAPON,
        || draw_weapon as *const () as usize,
        &DRAW_ORIGINAL,
    ),
    Edit::hook(
        0x004D_FA88,
        DRAW_WEAPON,
        || draw_weapon as *const () as usize,
        &DRAW_ORIGINAL,
    ),
];

// Whether somebody else has this weapon.
unsafe fn is_others(base: usize, weapon: Ptr) -> bool {
    type Owner = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    let owner: Owner = unsafe { std::mem::transmute(base + CLIENT_OWNER) };
    let owner = unsafe { owner(weapon) };
    !owner.is_null() && unsafe { *owner.byte_add(CLIENT_LOCAL).cast::<u8>() } == 0
}

// The weapon's own model has no bone in common with the player's, so that it
// lay at their feet. The prop in their hand is there in its place.
unsafe extern "thiscall" fn draw_weapon(drawable: Ptr, flags: i32, instance: Ptr) -> i32 {
    type Draw = unsafe extern "thiscall" fn(Ptr, i32, Ptr) -> i32;
    let address = DRAW_ORIGINAL.load(Ordering::Acquire);
    if unsafe { is_others(address - DRAW_WEAPON, drawable.byte_sub(DRAWABLE)) } {
        return 0;
    }
    let original: Draw = unsafe { std::mem::transmute(address) };
    unsafe { original(drawable, flags, instance) }
}

// The camera's think reads its owner's first-person viewmodel without looking.
// Another player has none here, so raising their camera would crash the game.
unsafe extern "thiscall" fn camera_think(think: Ptr) {
    type Think = unsafe extern "thiscall" fn(Ptr);
    let address = THINK_ORIGINAL.load(Ordering::Acquire);
    if unsafe { is_others(address - CAMERA_THINK, think.byte_sub(THINKABLE)) } {
        return;
    }
    let original: Think = unsafe { std::mem::transmute(address) };
    unsafe { original(think) };
}

// The server's CBaseEntity::m_fEffects. The client keeps it elsewhere.
const EFFECTS: usize = 0xA8;
const EF_DIMLIGHT: u8 = 4;
const EF_NODRAW: u8 = 0x20;
const ENGINE: usize = 0x0078_BD08;
const PRECACHE_MODEL: usize = 6;
const ACTIVE_WEAPON: usize = 0x000A_A280;
const CLASSNAME: usize = 0x60;
// Every prop carries this name, so copies restored from a save can be found.
const NAME: &CStr = c"mp_held";
// Long enough for the arm to come down with the item still in it.
const PUT_AWAY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq)]
struct Kind {
    model: &'static CStr,
    hand: &'static CStr,
    origin: [f32; 3],
    angles: [f32; 3],
    skin: &'static CStr,
    color: &'static CStr,
    scale: f32,
}

const PLAIN: Kind = Kind {
    model: c"",
    hand: c"",
    origin: [0.0; 3],
    angles: [0.0; 3],
    skin: c"0",
    color: c"255 255 255",
    scale: 1.0,
};
const SKINS: [&CStr; PLAYERS] = [c"0", c"1", c"2", c"3"];

const SCALE: usize = 0x38C;
const EF_BONEMERGE: u32 = 1;
const MOVE_TYPE: usize = 0xDA;
const MOVETYPE_NONE: u8 = 0;

const TORCH: Kind = Kind {
    model: c"models/weapons/w_light.mdl",
    hand: c"left_hand",
    origin: [2.72, 0.65, 1.0],
    angles: [-90.0, -60.65, 0.0],
    ..PLAIN
};
const CAMERA: Kind = Kind {
    model: c"models/weapons/w_camera.mdl",
    hand: c"right_hand",
    origin: [6.44, 6.9, 0.14],
    angles: [-40.29, -7.03, -17.87],
    ..PLAIN
};
const PHONE: Kind = Kind {
    model: c"models/props_office/mobile_phone_001.mdl",
    hand: c"right_hand",
    origin: [2.4, 1.0, 0.5],
    angles: [0.0, 90.0, 30.0],
    ..PLAIN
};
const RADIO_RIGHT: Kind = Kind {
    model: c"models/weapons/w_walkie.mdl",
    hand: c"right_hand",
    origin: [2.35, 1.14, 0.9],
    angles: [0.0, 90.0, 16.0],
    ..PLAIN
};
const RADIO_LEFT: Kind = Kind {
    model: RADIO_RIGHT.model,
    hand: c"left_hand",
    origin: [2.35, 1.14, -0.9],
    angles: [0.0, 90.0, 164.0],
    ..PLAIN
};

#[derive(Clone, Copy)]
struct Prop {
    kind: Kind,
    entity: usize,
    index: usize,
    wanted: Instant,
}

impl Prop {
    unsafe fn new(kind: Kind, entity: Ptr) -> Self {
        Self {
            kind,
            entity: entity as usize,
            // The entry index of the handle is the edict number.
            index: (unsafe { player::handle(entity) } & 0xFFFF) as usize,
            wanted: Instant::now(),
        }
    }
}

// A prop is gone only some time after it was removed. Until then whoever had it
// in their hands must not see it, for it would be right before their eyes.
const GONE: Duration = Duration::from_millis(500);

const PROPS: usize = 4;

// Per player: the left hand and the right hand.
struct Hands {
    props: [[Option<Prop>; PROPS]; PLAYERS],
    // Whose it was, its edict, and when it was removed.
    removed: Vec<(usize, usize, Instant)>,
    swept: bool,
}

static HANDS: Mutex<Hands> = Mutex::new(Hands {
    props: [[None; PROPS]; PLAYERS],
    removed: Vec::new(),
    swept: false,
});

// Models can only be added to the client's list while a map loads.
unsafe fn precache() {
    type Precache = unsafe extern "thiscall" fn(Ptr, Text, bool) -> i32;
    let Some(base) = player::server() else { return };
    let engine = unsafe { *((base + ENGINE) as *const Ptr) };
    if engine.is_null() {
        return;
    }
    let add: Precache = unsafe { std::mem::transmute(method(engine, PRECACHE_MODEL)) };
    let props = [TORCH, CAMERA, PHONE, RADIO_RIGHT].map(|kind| kind.model);
    let hands = props.into_iter().chain(radio::MODELS);
    for model in hands.chain(outfit::models()) {
        unsafe { add(engine, model.as_ptr(), true) };
    }
}

pub(crate) fn begin() {
    unsafe { precache() };
    if let Ok(mut hands) = HANDS.lock() {
        hands.props = [[None; PROPS]; PLAYERS];
        hands.removed.clear();
        hands.swept = false;
    }
}

// The edicts that the player in this slot must not be sent.
pub(crate) fn hidden_from(slot: usize) -> impl Iterator<Item = usize> {
    let own = HANDS.lock().map(|hands| {
        let props = slot.checked_sub(1).and_then(|i| hands.props.get(i));
        let held = props.into_iter().flatten().flatten();
        let removed = hands.removed.iter();
        let removed = removed.filter(|(whose, _, at)| *whose == slot && at.elapsed() < GONE);
        held.map(|prop| prop.index)
            .chain(removed.map(|(_, index, _)| *index))
            .collect::<Vec<_>>()
    });
    own.unwrap_or_default().into_iter()
}

unsafe fn still_there(prop: &Prop) -> Option<Ptr> {
    type Get = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    let edict = unsafe { player::edict(prop.index) };
    if edict.is_null() {
        return None;
    }
    let unknown = unsafe { *edict.byte_add(0x0C).cast::<Ptr>() };
    if unknown.is_null() {
        return None;
    }
    let get: Get = unsafe { std::mem::transmute(method(unknown, 5)) };
    let entity = unsafe { get(unknown) };
    (entity as usize == prop.entity && unsafe { player::name(entity) } == NAME).then_some(entity)
}

pub(super) unsafe fn remove(base: usize, entity: Ptr) {
    let remove: unsafe extern "C" fn(Ptr) = unsafe { std::mem::transmute(base + REMOVE) };
    unsafe { remove(entity) };
}

pub(super) unsafe fn entities(base: usize) -> Vec<Ptr> {
    type First = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    type Next = unsafe extern "thiscall" fn(Ptr, Ptr) -> Ptr;
    let first: First = unsafe { std::mem::transmute(base + FIRST_ENTITY) };
    let next: Next = unsafe { std::mem::transmute(base + NEXT_ENTITY) };
    // Neither method reads its object.
    let tools = std::ptr::null_mut();
    std::iter::successors(Some(unsafe { first(tools) }), |&entity| {
        Some(unsafe { next(tools, entity) })
    })
    .take_while(|entity| !entity.is_null())
    .collect()
}

unsafe fn sweep(base: usize) {
    for entity in unsafe { entities(base) } {
        if unsafe { player::name(entity) } == NAME {
            unsafe { remove(base, entity) };
        }
    }
}

pub(super) unsafe fn spawn(class: &CStr, keys: &[(&CStr, &CStr)]) -> Option<Ptr> {
    type Create = unsafe extern "C" fn(Text, i32, bool) -> Ptr;
    type SetKey = unsafe extern "thiscall" fn(Ptr, Ptr, Text, Text) -> bool;
    type Spawn = unsafe extern "C" fn(Ptr, bool) -> i32;
    let base = player::server()?;
    unsafe {
        let create: Create = std::mem::transmute(base + CREATE);
        let entity = create(class.as_ptr(), -1, true);
        if entity.is_null() {
            return None;
        }
        let set_key: SetKey = std::mem::transmute(base + SET_KEY);
        for (key, value) in keys {
            set_key(std::ptr::null_mut(), entity, key.as_ptr(), value.as_ptr());
        }
        let spawn: Spawn = std::mem::transmute(base + SPAWN);
        spawn(entity, true);
        Some(entity)
    }
}

pub(super) unsafe fn set_parent(base: usize, entity: Ptr, parent: Ptr) {
    type SetParent = unsafe extern "thiscall" fn(Ptr, Ptr, i32);
    let set: SetParent = unsafe { std::mem::transmute(base + SET_PARENT) };
    unsafe { set(entity, parent, -1) };
}

unsafe fn wear(base: usize, entity: Ptr, wearer: Ptr) {
    unsafe {
        set_parent(base, entity, wearer);
        entity.byte_add(MOVE_TYPE).cast::<u8>().write(MOVETYPE_NONE);
        let effects = entity.byte_add(EFFECTS).cast::<u32>();
        effects.write(effects.read() | EF_BONEMERGE);
    }
}

unsafe fn create(base: usize, player: Ptr, kind: Kind) -> Option<Prop> {
    type SetAttachment = unsafe extern "thiscall" fn(Ptr, Text, Text, bool);
    type SetVector = unsafe extern "thiscall" fn(Ptr, *const [f32; 3]);
    unsafe {
        let entity = spawn(
            c"prop_dynamic_override",
            &[
                (c"targetname", NAME),
                (c"model", kind.model),
                (c"solid", c"0"),
                (c"disableshadows", c"1"),
                (c"skin", kind.skin),
                (c"rendercolor", kind.color),
            ],
        )?;
        entity.byte_add(SCALE).cast::<f32>().write(kind.scale);
        if kind.hand.is_empty() {
            wear(base, entity, player);
            let origin: SetVector = std::mem::transmute(base + SET_ORIGIN);
            origin(entity, &kind.origin);
            return Some(Prop::new(kind, entity));
        }
        set_parent(base, entity, player);
        let attach: SetAttachment = std::mem::transmute(base + SET_ATTACHMENT);
        attach(
            entity,
            c"SetParentAttachment".as_ptr(),
            kind.hand.as_ptr(),
            false,
        );
        let origin: SetVector = std::mem::transmute(base + SET_ORIGIN);
        origin(entity, &kind.origin);
        let angles: SetVector = std::mem::transmute(base + SET_ANGLES);
        angles(entity, &kind.angles);
        Some(Prop::new(kind, entity))
    }
}

// The class of the item someone has in their hands.
pub(super) unsafe fn item(base: usize, player: Ptr) -> &'static CStr {
    type Active = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    let active: Active = unsafe { std::mem::transmute(base + ACTIVE_WEAPON) };
    let weapon = unsafe { active(player) };
    if weapon.is_null() {
        c""
    } else {
        unsafe { player::text_at(weapon, CLASSNAME) }
    }
}

unsafe fn wanted(base: usize, slot: usize, player: Ptr) -> [Option<Kind>; PROPS] {
    let effects = unsafe { *player.byte_add(EFFECTS).cast::<u8>() };
    if !unsafe { player::alive(player) } || effects & EF_NODRAW != 0 {
        return [None; PROPS];
    }
    let torch = effects & EF_DIMLIGHT != 0;
    let right = match unsafe { item(base, player) }.to_bytes() {
        b"infra_camera" => Some(CAMERA),
        b"infra_phone" => Some(PHONE),
        _ => None,
    };
    // The radio is only ever in a hand that holds nothing else.
    let radio = radio::shown(slot).0;
    let outfit = outfit::of(slot);
    [
        torch
            .then_some(TORCH)
            .or((radio == Place::Left).then_some(RADIO_LEFT)),
        right.or((radio == Place::Right).then_some(RADIO_RIGHT)),
        outfit.lanyard().map(|model| Kind {
            model,
            skin: SKINS[slot - 1],
            ..PLAIN
        }),
        outfit.hat().map(|hat| Kind {
            model: hat.model,
            hand: outfit::HEAD_NAME,
            origin: hat.origin,
            angles: hat.angles,
            skin: hat.skin,
            color: hat.color,
            scale: hat.scale,
        }),
    ]
}

// Once per server frame in a co-op game.
pub(crate) fn frame() {
    let Some(base) = player::server() else { return };
    let Ok(mut hands) = HANDS.lock() else { return };
    if !hands.swept {
        if unsafe { player::connected(HOST) }.is_none() {
            return;
        }
        unsafe { sweep(base) };
        hands.swept = true;
    }
    let now = Instant::now();
    let Hands { props, removed, .. } = &mut *hands;
    removed.retain(|(_, _, at)| now.duration_since(*at) < GONE);
    for (slot, props) in player::slots().zip(props) {
        let player = unsafe { player::connected(slot) };
        let kinds = player.map_or([None; PROPS], |p| unsafe { wanted(base, slot, p) });
        for (prop, kind) in props.iter_mut().zip(kinds) {
            if let Some(current) = prop {
                let entity = unsafe { still_there(current) };
                if entity.is_some() && kind == Some(current.kind) {
                    current.wanted = now;
                    continue;
                }
                // Kept a moment while being put away, unless something replaces it.
                if entity.is_some()
                    && kind.is_none()
                    && player.is_some()
                    && now.duration_since(current.wanted) < PUT_AWAY
                {
                    continue;
                }
                if let Some(entity) = entity {
                    removed.push((slot, current.index, now));
                    unsafe { remove(base, entity) };
                }
                *prop = None;
            }
            if let (Some(player), Some(kind)) = (player, kind) {
                *prop = unsafe { create(base, player, kind) };
                if prop.is_none() {
                    log("held: could not create a prop");
                }
            }
        }
    }
}
