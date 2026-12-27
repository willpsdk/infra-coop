use super::player::PLAYERS;
use super::{entities, outfit};
use crate::command::method;
use crate::console::log;
use crate::talk::stage::lock;
use crate::{Ptr, Text, steam};
use draw::{Picture, SIDE};
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod draw;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Card {
    pub steam: u64,
    pub name: String,
}

const CREATE_PROCEDURAL: (usize, usize) = (90, 0x0000_A930);
const KEEP: (usize, usize) = (10, 0x0002_FE60);
const SET_REGENERATOR: (usize, usize) = (12, 0x0002_E770);
const DOWNLOAD: (usize, usize) = (13, 0x0003_2CD0);
const WIDTH: usize = 14;
const HEIGHT: usize = 15;
const MIPS: usize = 17;
const FORMAT: usize = 20;
const IMAGE: usize = 38;
const BGRA: i32 = 12;
const FLAGS: i32 = 0x04 | 0x08 | 0x10 | 0x200 | 0x800 | 0x4_0000;

const SKIN: usize = 0x0AAC;

const NAMES: [&CStr; PLAYERS] = [
    c"models/player/mark/mark_badge_1",
    c"models/player/mark/mark_badge_2",
    c"models/player/mark/mark_badge_3",
    c"models/player/mark/mark_badge_4",
];

const LOOK: Duration = Duration::from_millis(500);
const ASK: Duration = Duration::from_secs(3);

struct Badge {
    texture: usize,
    card: Card,
    picture: Option<Picture>,
    asked: Option<Instant>,
    stale: bool,
}

struct Badges {
    all: [Badge; PLAYERS],
    looked: Option<Instant>,
}

static BADGES: Mutex<Badges> = Mutex::new(Badges {
    all: [const {
        Badge {
            texture: 0,
            card: Card {
                steam: 0,
                name: String::new(),
            },
            picture: None,
            asked: None,
            stale: false,
        }
    }; PLAYERS],
    looked: None,
});
static PIXELS: [Mutex<Vec<Vec<u8>>>; PLAYERS] = [const { Mutex::new(Vec::new()) }; PLAYERS];
static TRIED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct Regenerator {
    methods: &'static Methods,
    which: usize,
}

#[repr(C)]
struct Methods {
    regenerate: unsafe extern "thiscall" fn(*const Regenerator, Ptr, Ptr, Ptr),
    release: unsafe extern "thiscall" fn(*const Regenerator),
    has_scratch: unsafe extern "thiscall" fn(*const Regenerator) -> bool,
    scratch: unsafe extern "thiscall" fn(*const Regenerator) -> Ptr,
}

static METHODS: Methods = Methods {
    regenerate,
    release,
    has_scratch,
    scratch,
};
static REGENERATORS: [Regenerator; PLAYERS] = [
    regenerator(0),
    regenerator(1),
    regenerator(2),
    regenerator(3),
];

const fn regenerator(which: usize) -> Regenerator {
    Regenerator {
        methods: &METHODS,
        which,
    }
}

unsafe extern "thiscall" fn regenerate(this: *const Regenerator, _: Ptr, image: Ptr, _: Ptr) {
    type Number = unsafe extern "thiscall" fn(Ptr) -> i32;
    type Image = unsafe extern "thiscall" fn(Ptr, i32, i32, i32) -> *mut u8;
    let pixels = lock(&PIXELS[unsafe { (*this).which }]);
    unsafe {
        let get = |index| {
            let number: Number = std::mem::transmute(method(image, index));
            number(image)
        };
        if [WIDTH, HEIGHT, FORMAT].map(get) != [SIDE as i32, SIDE as i32, BGRA] {
            return;
        }
        let at: Image = std::mem::transmute(method(image, IMAGE));
        for (mip, pixels) in (0..get(MIPS)).zip(pixels.iter()) {
            let to = at(image, 0, 0, mip);
            if !to.is_null() {
                to.copy_from_nonoverlapping(pixels.as_ptr(), pixels.len());
            }
        }
    }
}

unsafe extern "thiscall" fn release(_: *const Regenerator) {}

unsafe extern "thiscall" fn has_scratch(_: *const Regenerator) -> bool {
    false
}

unsafe extern "thiscall" fn scratch(_: *const Regenerator) -> Ptr {
    std::ptr::null_mut()
}

fn module() -> Option<Ptr> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(name: Text) -> Ptr;
    }
    let module = unsafe { GetModuleHandleA(c"MaterialSystem.dll".as_ptr()) };
    (!module.is_null()).then_some(module)
}

unsafe fn materials(module: Ptr) -> Option<Ptr> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcAddress(module: Ptr, name: Text) -> *const std::ffi::c_void;
    }
    type Create = unsafe extern "C" fn(Text, *mut i32) -> Ptr;
    unsafe {
        let create = GetProcAddress(module, c"CreateInterface".as_ptr());
        if create.is_null() {
            return None;
        }
        let create: Create = std::mem::transmute(create);
        let object = create(c"VMaterialSystem080".as_ptr(), std::ptr::null_mut());
        (!object.is_null()).then_some(object)
    }
}

unsafe fn known(module: Ptr, object: Ptr, (index, rva): (usize, usize)) -> Option<usize> {
    let at = unsafe { method(object, index) } as usize;
    (at == module as usize + rva).then_some(at)
}

unsafe fn create(module: Ptr, materials: Ptr, which: usize) -> Option<Ptr> {
    type Create = unsafe extern "thiscall" fn(Ptr, Text, Text, i32, i32, i32, i32) -> Ptr;
    type Keep = unsafe extern "thiscall" fn(Ptr);
    type Set = unsafe extern "thiscall" fn(Ptr, *const Regenerator, bool);
    unsafe {
        let create: Create = std::mem::transmute(known(module, materials, CREATE_PROCEDURAL)?);
        let (name, side) = (NAMES[which].as_ptr(), SIDE as i32);
        let group = c"Model textures".as_ptr();
        let texture = create(materials, name, group, side, side, BGRA, FLAGS);
        if texture.is_null() {
            return None;
        }
        known(module, texture, DOWNLOAD)?;
        let keep: Keep = std::mem::transmute(known(module, texture, KEEP)?);
        let set: Set = std::mem::transmute(known(module, texture, SET_REGENERATOR)?);
        keep(texture);
        set(texture, &raw const REGENERATORS[which], true);
        Some(texture)
    }
}

pub(crate) fn prepare() {
    let Some(module) = module().filter(|_| !TRIED.swap(true, Ordering::AcqRel)) else {
        return;
    };
    let Some(materials) = (unsafe { materials(module) }) else {
        log("badge: no material system");
        return;
    };
    let mut made = 0;
    for (which, pixels) in PIXELS.iter().enumerate() {
        *lock(pixels) = draw::badge("", None);
        if let Some(texture) = unsafe { create(module, materials, which) } {
            made += 1;
            lock(&BADGES).all[which].texture = texture as usize;
            unsafe { download(texture) };
        }
    }
    log(&format!("badge: {made} textures"));
}

unsafe fn download(texture: Ptr) {
    type Download = unsafe extern "thiscall" fn(Ptr, Ptr, i32);
    unsafe {
        let download: Download = std::mem::transmute(method(texture, DOWNLOAD.0));
        download(texture, std::ptr::null_mut(), 0);
    }
}

pub(crate) fn stop() {
    let textures = {
        let mut badges = lock(&BADGES);
        badges
            .all
            .each_mut()
            .map(|badge| std::mem::take(&mut badge.texture))
    };
    for texture in textures.into_iter().filter(|&texture| texture != 0) {
        type Set = unsafe extern "thiscall" fn(Ptr, *const Regenerator, bool);
        unsafe {
            let texture = texture as Ptr;
            let set: Set = std::mem::transmute(method(texture, SET_REGENERATOR.0));
            set(texture, std::ptr::null(), true);
        }
    }
}

pub(super) fn own() -> Option<Card> {
    let steam = steam::me()?;
    let name = steam::name(steam);
    Some(Card { steam, name })
}

pub(super) fn name(slot: usize) -> String {
    let badges = lock(&BADGES);
    let known = slot.checked_sub(1).and_then(|i| badges.all.get(i));
    known
        .map(|badge| badge.card.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| format!("Player {slot}"))
}

pub(super) fn know(slot: usize, card: Card) {
    let mut badges = lock(&BADGES);
    let Some(badge) = slot.checked_sub(1).and_then(|i| badges.all.get_mut(i)) else {
        return;
    };
    if badge.card != card {
        if badge.card.steam != card.steam {
            badge.picture = None;
            badge.asked = None;
        }
        badge.card = card;
        badge.stale = true;
    }
}

impl Badge {
    fn look(&mut self, which: usize) -> Option<Ptr> {
        if self.texture == 0 {
            return None;
        }
        let waited = self.asked.is_none_or(|at| at.elapsed() >= ASK);
        if self.card.steam != 0 && self.picture.is_none() && waited {
            self.asked = Some(Instant::now());
            self.picture = steam::picture(self.card.steam).map(|(wide, high, pixels)| Picture {
                wide,
                high,
                pixels,
            });
            self.stale |= self.picture.is_some();
        }
        if !std::mem::take(&mut self.stale) {
            return None;
        }
        *lock(&PIXELS[which]) = draw::badge(&self.card.name, self.picture.as_ref());
        Some(self.texture as Ptr)
    }
}

pub(super) unsafe fn frame(client: usize) {
    for slot in 1..=PLAYERS {
        if let Some(player) = unsafe { entities::in_slot(client, slot) } {
            unsafe {
                let skin = outfit::skin(slot, player);
                player.byte_add(SKIN).cast::<i32>().write(skin);
            };
        }
    }
    let changed: Vec<Ptr> = {
        let mut badges = lock(&BADGES);
        if badges.looked.is_some_and(|at| at.elapsed() < LOOK) {
            return;
        }
        badges.looked = Some(Instant::now());
        let all = badges.all.iter_mut().enumerate();
        all.filter_map(|(which, badge)| badge.look(which)).collect()
    };
    for texture in changed {
        unsafe { download(texture) };
    }
}
