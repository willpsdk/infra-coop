use super::{Edit, entities, player::PLAYERS};
use crate::command::method;
use crate::console::log;
use crate::talk::stage::lock;
use crate::{Ptr, Text};
use looks::{HATS, LOOKS, Look};
use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

mod looks;
pub(super) mod page;
mod paint;

const FILE: &str = "infra_mp_outfit.txt";

const VALIDATE: usize = 0x0003_D790;
const VALIDATE_SLOT: usize = 53;
const SET_MODEL: usize = 0x0003_BCA0;
const ENGINE: usize = 0x0065_371C;
const LOAD_MODEL: usize = 13;
const LOCAL: usize = 0x19E8;
const PROP: usize = 0x0049_DB54;
const MERGED: usize = 0x0D44;
const BODY: usize = 0x0AB0;
const FLEX: usize = 0x0E58;
const FLEXES: usize = 96;

const MODEL: usize = 0x68;
const MODEL_INDEX: usize = 0x0003_2C90;
const RESET: usize = 0x0002_D4B0;

const ATTACHMENT: usize = 0x0002_2850;
const PLACE: usize = 0x0002_2780;
const SETUP_BONES: usize = 13;
const GLOBALS: usize = 0x005E_5704;
const TIME: usize = 0x0C;
const RENDERABLE: usize = 4;
const USED: i32 = 0x000F_FF00;
const BONES: usize = 128;
const LEFT_HAND: i32 = 1;
const RIGHT_HAND: i32 = 2;
const HEAD: i32 = 6;
pub(super) const HEAD_NAME: &CStr = c"chest";

type Matrix = [[f32; 4]; 3];

static VALIDATE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ATTACHMENT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static PLACE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static MODEL_INDEX_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static RESET_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static UNCHANGED: AtomicUsize = AtomicUsize::new(0);

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x004E_0C00,
        VALIDATE,
        || validate as *const () as usize,
        &VALIDATE_ORIGINAL,
    ),
    Edit::hook(
        0x004E_0AFC,
        ATTACHMENT,
        || attachment as *const () as usize,
        &ATTACHMENT_ORIGINAL,
    ),
    Edit::hook(
        0x004E_0B00,
        PLACE,
        || place as *const () as usize,
        &PLACE_ORIGINAL,
    ),
    Edit::call(
        0x0002_8D5B,
        MODEL_INDEX,
        || model_index as *const () as usize,
        &MODEL_INDEX_ORIGINAL,
    ),
    Edit::hook(
        0x004E_0CDC,
        RESET,
        || reset as *const () as usize,
        &RESET_ORIGINAL,
    ),
    paint::EDIT,
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Outfit {
    pub character: u8,
    pub hat: u8,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Hat {
    pub model: &'static CStr,
    pub skin: &'static CStr,
    pub color: &'static CStr,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub scale: f32,
}

impl Outfit {
    pub fn known(self) -> Self {
        let within = |x: u8, all: usize| if usize::from(x) < all { x } else { 0 };
        Self {
            character: within(self.character, LOOKS.len()),
            hat: within(self.hat, HATS.len()),
        }
    }

    fn look(self) -> &'static Look {
        &LOOKS[usize::from(self.known().character)]
    }

    pub fn lanyard(self) -> Option<&'static CStr> {
        Some(self.look().lanyard).filter(|model| !model.is_empty())
    }

    pub fn hat(self) -> Option<Hat> {
        let hat = &HATS[usize::from(self.known().hat)];
        let fit = self.look().hats[hat.shape];
        (!hat.model.is_empty()).then_some(Hat {
            model: hat.model,
            skin: hat.skin,
            color: hat.color,
            origin: fit.origin,
            angles: fit.angles,
            scale: fit.scale,
        })
    }

    fn read(text: &str) -> Self {
        let words: Vec<&str> = text
            .trim_start_matches('\u{feff}')
            .split_whitespace()
            .collect();
        let chosen = |name: &str| {
            let mut pairs = words.as_chunks::<2>().0.iter();
            pairs.find(|[key, _]| *key == name).map(|pair| pair[1])
        };
        let place = |at: Option<usize>| at.unwrap_or(0) as u8;
        Self {
            character: place(
                chosen("character").and_then(|key| LOOKS.iter().position(|x| x.key == key)),
            ),
            hat: place(chosen("hat").and_then(|key| HATS.iter().position(|x| x.key == key))),
        }
    }

    fn write(self) -> String {
        let hat = HATS[usize::from(self.known().hat)].key;
        format!("character {}\nhat {hat}\n", self.look().key)
    }
}

pub(super) fn models() -> impl Iterator<Item = &'static CStr> {
    let lanyards = LOOKS.iter().map(|look| look.lanyard);
    let hats = HATS.iter().map(|hat| hat.model);
    lanyards.chain(hats).filter(|model| !model.is_empty())
}

pub(super) fn characters() -> impl Iterator<Item = &'static str> {
    LOOKS.iter().map(|look| look.title)
}

pub(super) fn hats() -> impl Iterator<Item = &'static str> {
    HATS.iter().map(|hat| hat.title)
}

static OWN: Mutex<Option<Outfit>> = Mutex::new(None);
static OUTFITS: Mutex<[Outfit; PLAYERS]> = Mutex::new(
    [Outfit {
        character: 0,
        hat: 0,
    }; PLAYERS],
);

fn file() -> Option<PathBuf> {
    Some(crate::plugin_folder()?.parent()?.join("cfg").join(FILE))
}

pub(super) fn own() -> Outfit {
    *lock(&OWN).get_or_insert_with(|| {
        let text = file().and_then(|file| std::fs::read_to_string(file).ok());
        Outfit::read(&text.unwrap_or_default())
    })
}

pub(super) fn choose(outfit: Outfit) {
    let outfit = outfit.known();
    if own() == outfit {
        return;
    }
    *lock(&OWN) = Some(outfit);
    if !file().is_some_and(|file| std::fs::write(file, outfit.write()).is_ok()) {
        log("outfit: the choice could not be remembered");
    }
}

pub(super) fn know(slot: usize, outfit: Outfit) {
    let mut all = lock(&OUTFITS);
    if let Some(known) = slot.checked_sub(1).and_then(|i| all.get_mut(i)) {
        *known = outfit.known();
    }
}

pub(super) fn of(slot: usize) -> Outfit {
    let known = lock(&OUTFITS);
    slot.checked_sub(1)
        .and_then(|i| known.get(i).copied())
        .unwrap_or_default()
}

#[derive(Clone, Copy)]
struct Worn {
    entity: usize,
    character: u8,
}

static WORN: Mutex<[Worn; PLAYERS]> = Mutex::new(
    [Worn {
        entity: 0,
        character: 0,
    }; PLAYERS],
);

fn worn_by(entity: Ptr) -> Option<&'static Look> {
    let worn = lock(&WORN);
    let one = worn.iter().find(|one| one.entity == entity as usize)?;
    (one.character != 0).then(|| &LOOKS[usize::from(one.character)])
}

unsafe fn is_local(player: Ptr) -> bool {
    unsafe { *player.byte_add(LOCAL).cast::<u8>() != 0 }
}

pub(super) unsafe fn frame(client: usize) {
    for slot in 1..=PLAYERS {
        let player = unsafe { entities::in_slot(client, slot) };
        let player = player.filter(|&player| !unsafe { is_local(player) });
        let now = Worn {
            entity: player.map_or(0, |player| player as usize),
            character: of(slot).character,
        };
        let before = std::mem::replace(&mut lock(&WORN)[slot - 1], now);
        let Some(player) = player else { continue };
        let changed = before.entity != now.entity || before.character != now.character;
        if now.character != 0 || changed {
            let body = LOOKS[usize::from(now.character)].body;
            unsafe { player.byte_add(BODY).cast::<i32>().write(body) };
        }
        if changed {
            type Validate = unsafe extern "thiscall" fn(Ptr);
            unsafe {
                player.byte_add(FLEX).write_bytes(0, FLEXES * 4);
                let validate: Validate = std::mem::transmute(method(player, VALIDATE_SLOT));
                validate(player);
            }
        }
    }
}

pub(super) unsafe fn skin(slot: usize, player: Ptr) -> i32 {
    if of(slot).character != 0 && !unsafe { is_local(player) } {
        0
    } else {
        slot as i32 - 1
    }
}

unsafe fn model_of(base: usize, look: &Look) -> Ptr {
    type Load = unsafe extern "thiscall" fn(Ptr, Text, bool) -> Ptr;
    unsafe {
        let engine = *((base + ENGINE) as *const Ptr);
        let load: Load = std::mem::transmute(method(engine, LOAD_MODEL));
        load(engine, look.model.as_ptr(), false)
    }
}

unsafe extern "thiscall" fn model_index(entity: Ptr) -> i32 {
    type Index = unsafe extern "thiscall" fn(Ptr) -> i32;
    let address = MODEL_INDEX_ORIGINAL.load(Ordering::Acquire);
    unsafe {
        let unchanged = worn_by(entity).is_some_and(|look| {
            let model = model_of(address - MODEL_INDEX, look);
            !model.is_null() && *entity.byte_add(MODEL).cast::<Ptr>() == model
        });
        let kept = if unchanged { entity as usize } else { 0 };
        UNCHANGED.store(kept, Ordering::Release);
        let original: Index = std::mem::transmute(address);
        original(entity)
    }
}

unsafe extern "thiscall" fn reset(player: Ptr) {
    type Reset = unsafe extern "thiscall" fn(Ptr);
    if UNCHANGED.swap(0, Ordering::AcqRel) == player as usize {
        return;
    }
    let original: Reset = unsafe { std::mem::transmute(RESET_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(player) };
}

unsafe extern "thiscall" fn validate(player: Ptr) {
    type Validate = unsafe extern "thiscall" fn(Ptr);
    type SetModel = unsafe extern "thiscall" fn(Ptr, Ptr);
    let address = VALIDATE_ORIGINAL.load(Ordering::Acquire);
    let base = address - VALIDATE;
    unsafe {
        if let Some(look) = worn_by(player) {
            let model = model_of(base, look);
            if !model.is_null() {
                let set: SetModel = std::mem::transmute(base + SET_MODEL);
                set(player, model);
                loosen(base, player);
                return;
            }
        }
        let original: Validate = std::mem::transmute(address);
        original(player);
        loosen(base, player);
    }
}

unsafe fn loosen(base: usize, player: Ptr) {
    unsafe {
        for entity in entities::all_from(base, PLAYERS + 1) {
            if *entity.cast::<usize>() != base + PROP {
                continue;
            }
            let bones = *entity.byte_add(MERGED).cast::<Ptr>();
            if !bones.is_null() && *bones.byte_add(4).cast::<Ptr>() == player {
                bones.byte_add(4).cast::<[usize; 2]>().write([0; 2]);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Joints {
    pub model: usize,
    pub hands: [usize; 2],
    pub head: usize,
}

static JOINTS: Mutex<Vec<(usize, Joints)>> = Mutex::new(Vec::new());

pub(super) unsafe fn drawn(player: Ptr, joints: Joints) {
    let known = (player as usize, joints);
    {
        let mut all = lock(&JOINTS);
        match all.iter_mut().find(|(who, _)| *who == known.0) {
            Some(one) => *one = known,
            None => {
                if all.len() >= PLAYERS {
                    all.remove(0);
                }
                all.push(known);
            }
        }
    }
    if let Some(look) = worn_by(player) {
        unsafe { shape(player, joints.model as Ptr, look.face) };
    }
}

unsafe fn shape(player: Ptr, model: Ptr, wanted: &[&CStr]) {
    const COUNT: usize = 268;
    const FIRST: usize = 272;
    const SIZE: usize = 20;
    unsafe {
        let number = |at: Ptr, offset: usize| at.byte_add(offset).cast::<i32>().read_unaligned();
        let all = model.byte_add(number(model, FIRST) as usize);
        for index in 0..(number(model, COUNT) as usize).min(FLEXES) {
            let one = all.byte_add(index * SIZE);
            let name = CStr::from_ptr(one.byte_add(number(one, 4) as usize).cast());
            let weight = if wanted.contains(&name) { 1.0 } else { 0.0 };
            let weights = player.byte_add(FLEX).cast::<f32>();
            weights.add(index).write_unaligned(weight);
        }
    }
}

unsafe fn joint(this: Ptr, number: i32, base: usize) -> Option<Matrix> {
    type Setup = unsafe extern "thiscall" fn(Ptr, *mut Matrix, i32, i32, f32) -> bool;
    unsafe {
        let player = this.byte_sub(RENDERABLE);
        let joints = lock(&JOINTS)
            .iter()
            .find(|(who, _)| *who == player as usize)
            .map(|(_, joints)| *joints)?;
        let bone = match number {
            HEAD => joints.head,
            LEFT_HAND | RIGHT_HAND if worn_by(player).is_some() => {
                joints.hands[number as usize - 1]
            }
            _ => return None,
        };
        let globals = *((base + GLOBALS) as *const Ptr);
        let time = *globals.byte_add(TIME).cast::<f32>();
        let setup: Setup = std::mem::transmute(method(this, SETUP_BONES));
        let mut bones = [[[0.0; 4]; 3]; BONES];
        setup(this, bones.as_mut_ptr(), BONES as i32, USED, time).then(|| bones[bone])
    }
}

fn angles(matrix: &Matrix) -> [f32; 3] {
    let [x, y, z] = matrix;
    let flat = x[0].hypot(y[0]);
    let turn = if flat > 0.001 {
        [(-z[0]).atan2(flat), y[0].atan2(x[0]), z[1].atan2(z[2])]
    } else {
        [(-z[0]).atan2(flat), (-x[1]).atan2(y[1]), 0.0]
    };
    turn.map(f32::to_degrees)
}

unsafe extern "thiscall" fn attachment(this: Ptr, number: i32, out: *mut Matrix) -> bool {
    type Get = unsafe extern "thiscall" fn(Ptr, i32, *mut Matrix) -> bool;
    let address = ATTACHMENT_ORIGINAL.load(Ordering::Acquire);
    unsafe {
        if let Some(matrix) = joint(this, number, address - ATTACHMENT) {
            *out = matrix;
            return true;
        }
        let original: Get = std::mem::transmute(address);
        original(this, number, out)
    }
}

unsafe extern "thiscall" fn place(
    this: Ptr,
    number: i32,
    at: *mut [f32; 3],
    facing: *mut [f32; 3],
) -> bool {
    type Get = unsafe extern "thiscall" fn(Ptr, i32, *mut [f32; 3], *mut [f32; 3]) -> bool;
    let address = PLACE_ORIGINAL.load(Ordering::Acquire);
    unsafe {
        if let Some(matrix) = joint(this, number, address - PLACE) {
            *at = matrix.map(|row| row[3]);
            *facing = angles(&matrix);
            return true;
        }
        let original: Get = std::mem::transmute(address);
        original(this, number, at, facing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outfit_survives_being_written_down() {
        for character in 0..LOOKS.len() as u8 {
            for hat in 0..HATS.len() as u8 {
                let outfit = Outfit { character, hat };
                assert_eq!(outfit.known(), outfit);
                assert_eq!(Outfit::read(&outfit.write()), outfit);
            }
        }
        assert_eq!(Outfit::read(""), Outfit::default());
        assert_eq!(Outfit::read("hat nonsense character"), Outfit::default());
    }

    #[test]
    fn outfits_from_a_newer_version_are_no_trouble() {
        let strange = Outfit {
            character: 200,
            hat: 1,
        };
        assert_eq!(strange.known().character, 0);
        assert!(strange.lanyard().is_none() && strange.hat().is_some());
        assert!(Outfit::default().hat().is_none());
    }

    #[test]
    fn angles_are_the_ones_the_game_uses() {
        let near = |a: [f32; 3], b: [f32; 3]| {
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01), "{a:?}");
        };
        let still = [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 5.0],
            [0.0, 0.0, 1.0, 5.0],
        ];
        near(angles(&still), [0.0; 3]);
        let left = [
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        near(angles(&left), [0.0, 90.0, 0.0]);
        let up = [
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
        ];
        near(angles(&up), [-90.0, 0.0, 0.0]);
    }

    #[test]
    fn everyone_but_mark_gets_a_lanyard() {
        for (i, look) in LOOKS.iter().enumerate() {
            assert_eq!(look.lanyard.is_empty(), i == 0);
            assert_eq!(look.model.is_empty(), i == 0);
        }
        assert_eq!(models().count(), LOOKS.len() - 1 + HATS.len() - 1);
    }
}
