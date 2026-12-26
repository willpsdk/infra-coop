use super::talk::TALK_BUTTON;
use super::{Edit, cameras, held, player};
use crate::talk::stage::Radio as Place;
use crate::{Ptr, Text, command::method};
use player::PLAYERS;
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(crate) mod screen;

pub(crate) const COMMAND: &CStr = c"walkietalkie";
pub(super) const MODELS: [&CStr; 2] = [
    c"models/weapons/v_walkie_r.mdl",
    c"models/weapons/v_walkie_l.mdl",
];

const POST_THINK: usize = 0x002A_3920;
const FLASHLIGHT_ON: usize = 0x002A_17E0;
const SELECT_ITEM: usize = 0x0029_EDB0;
const GET_VIEW_MODEL: usize = 0x001B_36C0;
const VIEW_MODEL_NAME: usize = 0x4D8;
const LIGHT_ACTIVITY: usize = 0x1868;
const NEXT_WEAPON: usize = 0x182C;
const BUTTONS: usize = 0xB50;

const SEND_SEQUENCE: usize = 0x3A4 / 4;
const SET_MODEL: usize = 0x3A8 / 4;
const REMOVE_EFFECTS: usize = 0x3C0 / 4;
const EFFECTS: usize = 0xA8;
const EF_NODRAW: i32 = 0x20;

const IDLE: i32 = 0;
const DRAW: i32 = 1;
const HOLSTER: i32 = 2;
const PRESS: i32 = 3;
const TALK: i32 = 4;
const RELEASE: i32 = 5;
const DRAW_TIME: Duration = Duration::from_millis(430);
const HOLSTER_TIME: Duration = Duration::from_millis(520);
const THUMB_TIME: Duration = Duration::from_millis(260);

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LIGHT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SELECT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x005B_F818,
        POST_THINK,
        || post_think as *const () as usize,
        &ORIGINAL,
    ),
    Edit::hook(
        0x005B_F880,
        FLASHLIGHT_ON,
        || flashlight_on as *const () as usize,
        &LIGHT_ORIGINAL,
    ),
    Edit::hook(
        0x005B_F93C,
        SELECT_ITEM,
        || select_item as *const () as usize,
        &SELECT_ORIGINAL,
    ),
];

type FlashlightOn = unsafe extern "thiscall" fn(Ptr, bool) -> bool;
type SelectItem = unsafe extern "thiscall" fn(Ptr, Text, i32);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hand {
    Right,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Drawing,
    Up,
    Pressing,
    Talking,
    Releasing,
    Leaving,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    Flashlight,
    Camera,
    Phone,
}

impl Item {
    fn hand(self) -> Hand {
        match self {
            Item::Flashlight => Hand::Left,
            Item::Camera | Item::Phone => Hand::Right,
        }
    }

    fn named(name: &CStr) -> Option<Item> {
        match name.to_bytes() {
            b"infra_camera" => Some(Item::Camera),
            b"infra_phone" => Some(Item::Phone),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Answer {
    Go,
    Wait,
    No,
}

#[derive(Clone, Copy)]
struct Radio {
    wanted: bool,
    shown: Option<(Hand, Phase, Instant)>,
    next: Option<Item>,
    busy: bool,
    talks: bool,
}

const AWAY: Radio = Radio {
    wanted: false,
    shown: None,
    next: None,
    busy: false,
    talks: false,
};

struct Radios {
    slots: [Radio; PLAYERS],
}

static RADIOS: Mutex<Radios> = Mutex::new(Radios {
    slots: [AWAY; PLAYERS],
});

#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Clear(Hand, Option<Item>),
    Play(Hand, i32),
    Take(Hand),
}

impl Radio {
    fn hand(&self) -> Option<Hand> {
        self.shown.map(|(hand, ..)| hand)
    }

    fn press(&mut self, free: [bool; 2]) {
        self.wanted = !self.wanted && (self.shown.is_some() || free != [false, false]);
    }

    fn asked(&mut self, item: Item, free: [bool; 2]) -> Answer {
        let hand = item.hand();
        let other = match hand {
            Hand::Right => Hand::Left,
            Hand::Left => Hand::Right,
        };
        let room = free[other as usize] || !self.wanted || item == Item::Phone;
        if !room {
            return Answer::No;
        }
        if self.hand() == Some(hand) {
            self.next = Some(item);
            return Answer::Wait;
        }
        Answer::Go
    }

    fn step(&mut self, now: Instant, free: [bool; 2], ours: [bool; 2]) -> Step {
        if let Some((hand, phase, since)) = self.shown {
            let past = now.saturating_duration_since(since);
            if ours[hand as usize] {
                let stays = self.wanted && self.next.is_none() && !self.busy;
                let (next, sequence) = match phase {
                    Phase::Leaving if stays => (Phase::Drawing, DRAW),
                    Phase::Leaving if past >= HOLSTER_TIME => {
                        self.shown = None;
                        return Step::Clear(hand, self.next.take());
                    }
                    Phase::Leaving => return Step::Nothing,
                    _ if !stays => (Phase::Leaving, HOLSTER),
                    Phase::Drawing if past < DRAW_TIME => return Step::Nothing,
                    Phase::Drawing | Phase::Up | Phase::Releasing if self.talks => {
                        (Phase::Pressing, PRESS)
                    }
                    Phase::Pressing | Phase::Talking if !self.talks => (Phase::Releasing, RELEASE),
                    Phase::Pressing if past >= THUMB_TIME => (Phase::Talking, TALK),
                    Phase::Releasing if past >= THUMB_TIME => (Phase::Up, IDLE),
                    Phase::Drawing => (Phase::Up, IDLE),
                    _ => return Step::Nothing,
                };
                self.shown = Some((hand, next, now));
                return Step::Play(hand, sequence);
            }
            self.shown = None;
            self.next = None;
        }
        for hand in [Hand::Right, Hand::Left] {
            if ours[hand as usize] {
                return Step::Clear(hand, None);
            }
        }
        if self.wanted && !self.busy {
            for hand in [Hand::Right, Hand::Left] {
                if free[hand as usize] {
                    self.shown = Some((hand, Phase::Drawing, now));
                    return Step::Take(hand);
                }
            }
        }
        Step::Nothing
    }
}

pub(crate) fn begin() {
    if let Ok(mut radios) = RADIOS.lock() {
        radios.slots = [AWAY; PLAYERS];
    }
}

pub(super) fn shown(slot: usize) -> (Place, bool) {
    let radios = RADIOS.lock();
    match radios.map(|radios| radios.slots[slot - 1].shown) {
        Ok(Some((hand, phase, _))) if !matches!(phase, Phase::Drawing | Phase::Leaving) => {
            let place = match hand {
                Hand::Right => Place::Right,
                Hand::Left => Place::Left,
            };
            (place, matches!(phase, Phase::Pressing | Phase::Talking))
        }
        _ => (Place::Pocket, false),
    }
}

pub(crate) unsafe fn press(slot: usize) {
    let (Some(base), Some(player)) = (player::server(), unsafe { player::in_slot(slot) }) else {
        return;
    };
    if !unsafe { player::alive(player) } {
        return;
    }
    let free = unsafe { free(base, player) };
    if let Ok(mut radios) = RADIOS.lock() {
        radios.slots[slot - 1].press(free);
    }
}

unsafe fn ask(player: Ptr, item: Item) -> Answer {
    let slot = unsafe { player::slot_of_entity(player) };
    let Some(base) = player::server().filter(|_| player::slots().contains(&slot)) else {
        return Answer::Go;
    };
    let free = unsafe { free(base, player) };
    match RADIOS.lock() {
        Ok(mut radios) => radios.slots[slot - 1].asked(item, free),
        Err(_) => Answer::Go,
    }
}

unsafe extern "thiscall" fn flashlight_on(this: Ptr, quiet: bool) -> bool {
    unsafe {
        if ask(this, Item::Flashlight) != Answer::Go {
            return false;
        }
        let original: FlashlightOn = std::mem::transmute(LIGHT_ORIGINAL.load(Ordering::Acquire));
        original(this, quiet)
    }
}

unsafe extern "thiscall" fn select_item(this: Ptr, name: Text, subtype: i32) {
    unsafe {
        let item = (!name.is_null())
            .then(|| Item::named(CStr::from_ptr(name)))
            .flatten();
        if item.is_some_and(|item| ask(this, item) != Answer::Go) {
            return;
        }
        let original: SelectItem = std::mem::transmute(SELECT_ORIGINAL.load(Ordering::Acquire));
        original(this, name, subtype);
    }
}

unsafe fn bring_up(player: Ptr, item: Item) {
    unsafe {
        let name = match item {
            Item::Flashlight => {
                let on: FlashlightOn = std::mem::transmute(LIGHT_ORIGINAL.load(Ordering::Acquire));
                on(player, false);
                return;
            }
            Item::Camera => c"infra_camera",
            Item::Phone => c"infra_phone",
        };
        let select: SelectItem = std::mem::transmute(SELECT_ORIGINAL.load(Ordering::Acquire));
        select(player, name.as_ptr(), 0);
    }
}

unsafe fn view_model(base: usize, player: Ptr, hand: Hand) -> Ptr {
    type Get = unsafe extern "thiscall" fn(Ptr, i32) -> Ptr;
    let get: Get = unsafe { std::mem::transmute(base + GET_VIEW_MODEL) };
    unsafe { get(player, hand as i32) }
}

unsafe fn free(base: usize, player: Ptr) -> [bool; 2] {
    let weapon = unsafe { held::item(base, player) };
    let switching = unsafe { *player.byte_add(NEXT_WEAPON).cast::<i32>() } != -1;
    let light = unsafe { *player.byte_add(LIGHT_ACTIVITY).cast::<i32>() } != -1;
    [
        !switching && (weapon.is_empty() || weapon == c"infra_hands"),
        !light,
    ]
}

unsafe extern "thiscall" fn post_think(this: Ptr) {
    let original: unsafe extern "thiscall" fn(Ptr) =
        unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    unsafe {
        original(this);
        update(this);
    }
}

unsafe fn update(player: Ptr) {
    let slot = unsafe { player::slot_of_entity(player) };
    let Some(base) = player::server().filter(|_| player::slots().contains(&slot)) else {
        return;
    };
    let models = [Hand::Right, Hand::Left].map(|hand| unsafe { view_model(base, player, hand) });
    if models.iter().any(|model| model.is_null()) {
        return;
    }
    let ours = [0, 1]
        .map(|hand| unsafe { MODELS.contains(&player::text_at(models[hand], VIEW_MODEL_NAME)) });
    let free = unsafe { free(base, player) };
    let alive = unsafe { player::alive(player) };
    let busy = !unsafe { cameras::own_eyes(player) };
    let talks = unsafe { *player.byte_add(BUTTONS).cast::<u32>() } & TALK_BUTTON != 0;
    let step = {
        let Ok(mut radios) = RADIOS.lock() else {
            return;
        };
        let radio = &mut radios.slots[slot - 1];
        if !alive {
            *radio = AWAY;
        }
        radio.busy = busy;
        radio.talks = talks;
        radio.step(Instant::now(), free, ours)
    };
    unsafe {
        match step {
            Step::Nothing => {}
            Step::Clear(hand, item) => {
                set_model(models[hand as usize], c"");
                if let Some(item) = item {
                    bring_up(player, item);
                }
                return;
            }
            Step::Play(hand, sequence) => play(models[hand as usize], sequence),
            Step::Take(hand) => {
                let model = models[hand as usize];
                set_model(model, MODELS[hand as usize]);
                play(model, DRAW);
                show(model);
            }
        }
        for hand in [0, 1].into_iter().filter(|&hand| ours[hand]) {
            show(models[hand]);
        }
    }
}

unsafe fn show(model: Ptr) {
    type Effects = unsafe extern "thiscall" fn(Ptr, i32);
    unsafe {
        if *model.byte_add(EFFECTS).cast::<i32>() & EF_NODRAW != 0 {
            let remove: Effects = std::mem::transmute(method(model, REMOVE_EFFECTS));
            remove(model, EF_NODRAW);
        }
    }
}

unsafe fn set_model(model: Ptr, name: &'static CStr) {
    type SetModel = unsafe extern "thiscall" fn(Ptr, Text, Ptr);
    unsafe {
        let set: SetModel = std::mem::transmute(method(model, SET_MODEL));
        set(model, name.as_ptr(), std::ptr::null_mut());
    }
}

unsafe fn play(model: Ptr, sequence: i32) {
    type Send = unsafe extern "thiscall" fn(Ptr, i32);
    unsafe {
        let send: Send = std::mem::transmute(method(model, SEND_SEQUENCE));
        send(model, sequence);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [bool; 2] = [false, false];
    const RIGHT: [bool; 2] = [true, false];
    const LEFT: [bool; 2] = [false, true];
    const BOTH: [bool; 2] = [true, true];

    fn up(hand: Hand, now: Instant) -> Radio {
        Radio {
            wanted: true,
            shown: Some((hand, Phase::Up, now)),
            ..AWAY
        }
    }

    #[test]
    fn it_takes_the_free_hand() {
        for (free, step) in [
            (BOTH, Step::Take(Hand::Right)),
            (RIGHT, Step::Take(Hand::Right)),
            (LEFT, Step::Take(Hand::Left)),
            (NONE, Step::Nothing),
        ] {
            let mut radio = AWAY;
            radio.press(free);
            assert_eq!(radio.wanted, free != NONE);
            assert_eq!(radio.step(Instant::now(), free, NONE), step);
        }
    }

    #[test]
    fn it_comes_up_and_goes_away() {
        let start = Instant::now();
        let mut radio = AWAY;
        radio.press(BOTH);
        assert_eq!(radio.step(start, BOTH, NONE), Step::Take(Hand::Right));
        assert_eq!(radio.step(start, BOTH, RIGHT), Step::Nothing);
        let up = start + DRAW_TIME;
        assert_eq!(radio.step(up, BOTH, RIGHT), Step::Play(Hand::Right, IDLE));
        radio.press(BOTH);
        assert_eq!(
            radio.step(up, BOTH, RIGHT),
            Step::Play(Hand::Right, HOLSTER)
        );
        assert_eq!(radio.step(up, BOTH, RIGHT), Step::Nothing);
        let gone = up + HOLSTER_TIME;
        assert_eq!(
            radio.step(gone, BOTH, RIGHT),
            Step::Clear(Hand::Right, None)
        );
        assert_eq!(radio.step(gone, BOTH, NONE), Step::Nothing);
    }

    #[test]
    fn it_changes_hands_for_an_item() {
        for (item, from, to, ours, after) in [
            (Item::Flashlight, Hand::Left, Hand::Right, LEFT, RIGHT),
            (Item::Camera, Hand::Right, Hand::Left, RIGHT, LEFT),
            (Item::Phone, Hand::Right, Hand::Left, RIGHT, LEFT),
        ] {
            let start = Instant::now();
            let mut radio = up(from, start);
            assert_eq!(radio.asked(item, BOTH), Answer::Wait);
            assert_eq!(radio.step(start, BOTH, ours), Step::Play(from, HOLSTER));
            let gone = start + HOLSTER_TIME;
            assert_eq!(radio.step(gone, BOTH, ours), Step::Clear(from, Some(item)));
            assert_eq!(radio.step(gone, after, NONE), Step::Take(to));
        }
    }

    #[test]
    fn an_item_with_its_own_hand_comes_up_beside_it() {
        let now = Instant::now();
        assert_eq!(
            up(Hand::Right, now).asked(Item::Flashlight, BOTH),
            Answer::Go
        );
        assert_eq!(up(Hand::Left, now).asked(Item::Camera, BOTH), Answer::Go);
        assert_eq!(AWAY.clone().asked(Item::Camera, RIGHT), Answer::Go);
    }

    #[test]
    fn a_third_item_stays_away() {
        let now = Instant::now();
        assert_eq!(up(Hand::Right, now).asked(Item::Camera, RIGHT), Answer::No);
        assert_eq!(
            up(Hand::Left, now).asked(Item::Flashlight, LEFT),
            Answer::No
        );
        let mut radio = AWAY;
        radio.press(NONE);
        assert!(!radio.wanted);
    }

    #[test]
    fn the_phone_gets_its_hand_and_gives_it_back() {
        let start = Instant::now();
        let mut radio = up(Hand::Right, start);
        assert_eq!(radio.asked(Item::Phone, RIGHT), Answer::Wait);
        radio.step(start, RIGHT, RIGHT);
        let gone = start + HOLSTER_TIME;
        assert_eq!(
            radio.step(gone, RIGHT, RIGHT),
            Step::Clear(Hand::Right, Some(Item::Phone))
        );
        assert_eq!(radio.step(gone, NONE, NONE), Step::Nothing);
        assert_eq!(radio.step(gone, RIGHT, NONE), Step::Take(Hand::Right));
    }

    #[test]
    fn it_is_out_of_the_way_at_a_computer() {
        let start = Instant::now();
        let mut radio = up(Hand::Right, start);
        radio.busy = true;
        assert_eq!(
            radio.step(start, BOTH, RIGHT),
            Step::Play(Hand::Right, HOLSTER)
        );
        let gone = start + HOLSTER_TIME;
        assert_eq!(
            radio.step(gone, BOTH, RIGHT),
            Step::Clear(Hand::Right, None)
        );
        assert_eq!(radio.step(gone, BOTH, NONE), Step::Nothing);
        radio.busy = false;
        assert_eq!(radio.step(gone, BOTH, NONE), Step::Take(Hand::Right));
    }

    #[test]
    fn the_thumb_follows_the_talk_button() {
        let start = Instant::now();
        for (hand, ours) in [(Hand::Right, RIGHT), (Hand::Left, LEFT)] {
            let mut radio = up(hand, start);
            let mut at = |talks: bool, after: u64| {
                radio.talks = talks;
                radio.step(start + Duration::from_millis(after), BOTH, ours)
            };
            assert_eq!(at(false, 0), Step::Nothing);
            assert_eq!(at(true, 10), Step::Play(hand, PRESS));
            assert_eq!(at(true, 100), Step::Nothing);
            assert_eq!(at(true, 300), Step::Play(hand, TALK));
            assert_eq!(at(true, 5000), Step::Nothing);
            assert_eq!(at(false, 5010), Step::Play(hand, RELEASE));
            assert_eq!(at(true, 5050), Step::Play(hand, PRESS));
            assert_eq!(at(false, 5060), Step::Play(hand, RELEASE));
            assert_eq!(at(false, 5400), Step::Play(hand, IDLE));
            assert_eq!(at(false, 5500), Step::Nothing);
        }
    }

    #[test]
    fn a_radio_in_use_can_be_put_away() {
        let start = Instant::now();
        let mut radio = up(Hand::Right, start);
        radio.talks = true;
        let step = radio.step(start, BOTH, RIGHT);
        assert_eq!(step, Step::Play(Hand::Right, PRESS));
        radio.press(BOTH);
        let step = radio.step(start, BOTH, RIGHT);
        assert_eq!(step, Step::Play(Hand::Right, HOLSTER));
        radio.press(BOTH);
        let step = radio.step(start, BOTH, RIGHT);
        assert_eq!(step, Step::Play(Hand::Right, DRAW));
        assert_eq!(radio.step(start, BOTH, RIGHT), Step::Nothing);
        let step = radio.step(start + DRAW_TIME, BOTH, RIGHT);
        assert_eq!(step, Step::Play(Hand::Right, PRESS));
    }

    #[test]
    fn a_saved_radio_is_cleared() {
        let mut radio = AWAY;
        let step = radio.step(Instant::now(), BOTH, LEFT);
        assert_eq!(step, Step::Clear(Hand::Left, None));
    }
}
