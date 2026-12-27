//! Voice chat the way sound really behaves, and walkie-talkies that work. The
//! games tell each other what everybody says and where they are, and
//! `crate::talk` turns that into what each player hears.

use super::player::{self, HOST, PLAYERS};
use super::{
    Edit, achievements, badge, cameras, client_base, entities, outfit, passenger, radio, ride,
    signal,
};
use crate::command::{method, number};
use crate::talk::crew::{Crew, Level};
use crate::talk::mixer::View;
use crate::talk::stage::{Moment, Person, Radio, lock};
use crate::talk::stream::{Piece, Stream};
use crate::{CStr, Ptr, Text, epic, online, session, steam};
use message::{Message, People, Someone, Sound, Who};
use speech::{News, Speech};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(super) mod choice;
pub(crate) mod go;
mod message;
pub(super) mod post;
mod speech;
mod things;
mod volumes;

type Vec3 = [f32; 3];

// client.dll 6905.
const FRAME: usize = 0x0009_7610;
const LEVEL_INIT: usize = 0x0009_5530;
const LEVEL_SHUTDOWN: usize = 0x0009_84F0;
// The first thing in every frame, also in one that is not drawn.
const FRAME_START: i32 = 0;
const VIEW_ORIGIN: usize = 0x006C_B444;
const VIEW_ANGLES: usize = 0x006C_B4A8;
const EYE_POSITION: usize = 0x0021_54F0;
const EYE_ANGLES: usize = 0x001E_46C0;
// CInput::GetButtonBits
const INPUT: usize = 0x005F_523C;
const BUTTONS: usize = 2;
pub(super) const TALK_BUTTON: u32 = 0x800;

// How often the host says where everybody is, and everybody who they are.
const TELL: Duration = Duration::from_millis(50);
const INTRODUCE: Duration = Duration::from_secs(1);
const LOOK: Duration = Duration::from_millis(100);
const SETTINGS: Duration = Duration::from_millis(250);
// The radio still makes a sound after it is put away.
const LINGER: Duration = Duration::from_secs(4);
// What was said during a longer pause than this is no news any more.
const STALL: Duration = Duration::from_millis(300);
// Units between where two games see a player, if both look at the same moment.
const SAME: f32 = 60.0;
// What comes through Epic's voice room arrives later than the host's word that
// a button was let go, and ends with silence.
const EPIC_LATE: Duration = Duration::from_millis(210);
const EPIC_PAUSE: u32 = 30;
const SILENCE: f32 = 0.0004;
// From between the eyes to the mouth.
const MOUTH_AHEAD: f32 = 4.0;
const MOUTH_BELOW: f32 = 3.0;

static RADIOS: [AtomicU8; PLAYERS] = [const { AtomicU8::new(0) }; PLAYERS];
static ORIGINALS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

// CHLClient's FrameStageNotify, LevelInitPreEntity and LevelShutdown.
pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        0x004A_75B4,
        FRAME,
        || frame_stage as *const () as usize,
        &ORIGINALS[0],
    ),
    Edit::hook(
        0x004A_7538,
        LEVEL_INIT,
        || level_init as *const () as usize,
        &ORIGINALS[1],
    ),
    Edit::hook(
        0x004A_7544,
        LEVEL_SHUTDOWN,
        || level_shutdown as *const () as usize,
        &ORIGINALS[2],
    ),
];

// How somebody's voice gets here.
#[derive(Clone, Copy, Default)]
struct Way {
    epic: bool,
    // The number of the last piece from Epic, and how many since were silent.
    number: u32,
    silent: u32,
    // When they last had the button of their radio down.
    pressed: Option<Instant>,
}

struct Talk {
    crew: Option<Crew>,
    level: Option<Level>,
    // Whether the crew knows about the level.
    level_known: bool,
    // What the host said last, and before that.
    people: People,
    before: People,
    told: Instant,
    names: things::Names,
    speech: Speech,
    ways: [Way; PLAYERS],
    // What the host knows about this player.
    me: Who,
    volume: f32,
    headphones: bool,
    // When things were done for the last time.
    frame: Instant,
    looked: Option<Instant>,
    set: Option<Instant>,
    introduced: Option<Instant>,
    shown: Option<Instant>,
    dressed: Option<Instant>,
    radio_out: Option<Instant>,
}

static TALK: Mutex<Option<Talk>> = Mutex::new(None);
// Who sits where, by the numbers they have in the room.
static IDS: Mutex<[Who; PLAYERS]> = Mutex::new([Who { id: 0, epic: false }; PLAYERS]);
static TOLD: Mutex<Option<Instant>> = Mutex::new(None);

// Whether so much time has gone by, which then begins anew.
fn due(last: &mut Option<Instant>, every: Duration) -> bool {
    let due = last.is_none_or(|at| at.elapsed() >= every);
    if due {
        *last = Some(Instant::now());
    }
    due
}

// Where someone with these angles looks, and what is left and up for them.
fn axes([pitch, yaw, roll]: Vec3) -> [Vec3; 3] {
    let [(sp, cp), (sy, cy), (sr, cr)] = [pitch, yaw, roll].map(|a| a.to_radians().sin_cos());
    [
        [cp * cy, cp * sy, -sp],
        [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, sr * cp],
        [cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp],
    ]
}

fn apart(a: &Vec3, b: &Vec3) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

fn mouth(eyes: &Vec3, forward: &Vec3) -> Vec3 {
    let mut at: Vec3 = std::array::from_fn(|i| eyes[i] + MOUTH_AHEAD * forward[i]);
    at[2] -= MOUTH_BELOW;
    at
}

// Between two reports, someone is on the way from one place to the next.
fn between(before: Option<&Someone>, now: &Someone, part: f32) -> Vec3 {
    match before {
        Some(before) if apart(&before.eyes, &now.eyes) < 2.0 * SAME => std::array::from_fn(|i| {
            before.eyes[i] + (now.eyes[i] - before.eyes[i]) * part.clamp(0.0, 1.0)
        }),
        _ => now.eyes,
    }
}

impl Talk {
    fn new() -> Self {
        Self {
            crew: None,
            level: None,
            level_known: false,
            people: People::default(),
            before: People::default(),
            told: Instant::now(),
            names: things::Names::default(),
            speech: Speech::new(),
            ways: [Way::default(); PLAYERS],
            me: Who::default(),
            volume: 1.0,
            headphones: true,
            frame: Instant::now(),
            looked: None,
            set: None,
            introduced: None,
            shown: None,
            dressed: None,
            radio_out: None,
        }
    }

    fn crew(&mut self) -> &Crew {
        self.crew.get_or_insert_with(Crew::start)
    }

    fn know_level(&mut self) {
        if !self.level_known {
            self.level_known = true;
            let level = self.level.clone();
            self.crew().wish(|wishes| wishes.level = level);
        }
    }

    fn rest(&mut self) {
        self.people = People::default();
        self.speech.rest();
        if let Some(crew) = &self.crew {
            crew.wish(|wishes| {
                wishes.on = false;
                wishes.microphone = None;
            });
        }
    }

    fn hear_of(&mut self, people: People) {
        for (radio, one) in RADIOS.iter().zip(&people) {
            let state = one.map_or(0, |one| one.radio as u8 | u8::from(one.pressed) << 7);
            radio.store(state, Ordering::Relaxed);
        }
        for (i, one) in people.iter().enumerate() {
            // Whoever comes next begins anew.
            if one.is_none() && self.people[i].is_some() {
                self.start_anew(i, false);
            }
        }
        self.before = std::mem::replace(&mut self.people, people);
        self.told = Instant::now();
    }

    fn start_anew(&mut self, i: usize, epic: bool) {
        self.ways[i] = Way {
            epic,
            number: speech::first_number(),
            ..Way::default()
        };
        if let Some(crew) = &self.crew {
            *lock(&crew.shared().streams[i]) = Stream::new();
        }
    }

    // A piece of a voice that came through the game.
    fn hear(&mut self, slot: usize, number: u32, sound: Sound, pressed: bool, last: bool) {
        let Some(i) = slot.checked_sub(HOST).filter(|&i| i < PLAYERS) else {
            return;
        };
        if self.ways[i].epic {
            self.start_anew(i, false);
        }
        let Some(crew) = &self.crew else { return };
        let piece = match sound {
            Sound::Own(frames, data) => Piece::Packed(data, usize::from(frames)),
            Sound::Steam(data) => Piece::Samples(steam::unpack_voice(&data).unwrap_or_default()),
            Sound::End => Piece::Silence(0),
        };
        lock(&crew.shared().streams[i]).push(number, piece, pressed, last);
    }

    // What came through Epic's voice room. It never ends there, so silence is
    // left out.
    fn hear_epic(&mut self) {
        for (id, samples) in epic::voice::said() {
            let mut people = self.people.iter();
            let Some(i) = people.position(|one| one.is_some_and(|one| one.who.id == id)) else {
                continue;
            };
            let silent = samples.iter().all(|x| x.abs() < SILENCE);
            if !self.ways[i].epic {
                if silent {
                    continue;
                }
                self.start_anew(i, true);
            }
            let way = &mut self.ways[i];
            way.silent = if silent { way.silent + 1 } else { 0 };
            if way.silent > EPIC_PAUSE {
                continue;
            }
            way.number = way.number.wrapping_add(1);
            let last = way.silent == EPIC_PAUSE;
            if let Some(crew) = &self.crew {
                let piece = Piece::Samples(samples);
                lock(&crew.shared().streams[i]).push(way.number, piece, false, last);
            }
        }
    }

    // Whether somebody's radio still sends what this player hears now.
    fn presses(&mut self, i: usize, one: &Someone) -> bool {
        let way = &mut self.ways[i];
        if one.pressed {
            way.pressed = Some(Instant::now());
        }
        one.pressed || way.epic && way.pressed.is_some_and(|at| at.elapsed() < EPIC_LATE)
    }

    // Where the player on this computer listens from.
    unsafe fn view(&self, base: usize, slot: usize) -> (Vec3, Vec3) {
        unsafe {
            if self.people[slot - 1].is_some_and(|me| me.away)
                && let Some(player) = entities::in_slot(base, slot)
            {
                return eyes(base, player);
            }
            (
                *((base + VIEW_ORIGIN) as *const Vec3),
                *((base + VIEW_ANGLES) as *const Vec3),
            )
        }
    }

    // Where another player looks from, and which way.
    unsafe fn sight(&self, base: usize, slot: usize, one: &Someone) -> (Vec3, Vec3) {
        if let Some(player) = unsafe { entities::in_slot(base, slot) } {
            if let Some(view) = passenger::view(player) {
                return view;
            }
            let seen = unsafe { eyes(base, player) };
            // Out of sight, the game does not keep track of them.
            if apart(&seen.0, &one.eyes) < SAME {
                return seen;
            }
        }
        let part = self.told.elapsed().as_secs_f32() / TELL.as_secs_f32();
        let at = between(self.before[slot - 1].as_ref(), one, part);
        (at, [one.angles[0], one.angles[1], 0.0])
    }

    fn settings(&mut self) {
        if due(&mut self.set, SETTINGS) {
            let is = |name: &CStr| number(name).unwrap_or(0.0);
            let muted = is(c"snd_mute_losefocus") != 0.0 && !in_front();
            self.volume = if muted {
                0.0
            } else {
                is(c"volume").clamp(0.0, 1.0)
            };
            // The game's own setting: 1 stands for headphones.
            self.headphones = is(c"windows_speaker_config") == 1.0;
        }
    }

    // Everything that has to be done in each frame. Returns what there is to
    // tell the others.
    unsafe fn frame(&mut self, base: usize) -> Vec<News> {
        let mut news = Vec::new();
        let stalled = self.frame.elapsed() > STALL;
        self.frame = Instant::now();
        let Some(seat) = (unsafe { post::seat() }) else {
            self.rest();
            return news;
        };
        let me = seat.slot - 1;
        if due(&mut self.shown, INTRODUCE)
            && let Some(card) = badge::own()
        {
            badge::know(seat.slot, card.clone());
            news.push(News::Tell(Message::Card(card).pack()));
        }
        let outfit = outfit::own();
        if due(&mut self.dressed, INTRODUCE) || outfit != outfit::of(seat.slot) {
            outfit::know(seat.slot, outfit);
            news.push(News::Tell(Message::Outfit(outfit).pack()));
        }
        if due(&mut self.introduced, INTRODUCE)
            && let Some(id) = online::me()
        {
            let epic = online::epic() && epic::voice::ready();
            self.me = Who { id, epic };
            news.push(News::Tell(Message::Me(self.me).pack()));
        }
        let own = self.people[me];
        let in_hand = own.is_some_and(|me| matches!(me.radio, Radio::Right | Radio::Left));
        if in_hand {
            self.radio_out = Some(Instant::now());
        }
        let mut others = self.people.iter().enumerate();
        let others = others.any(|(i, one)| i != me && one.is_some());
        if !others && self.radio_out.is_none_or(|at| at.elapsed() > LINGER) {
            self.rest_quietly();
            return news;
        }
        self.know_level();
        self.settings();
        let pressed = in_hand && unsafe { buttons(base) } & TALK_BUTTON != 0;
        let (ear, angles) = unsafe { self.view(base, seat.slot) };
        let [forward, left, up] = axes(angles);
        self.hear_epic();
        let mut people = [None; PLAYERS];
        for (i, one) in self.people.into_iter().enumerate() {
            let Some(one) = &one else { continue };
            let (at, facing) = if i == me {
                (ear, forward)
            } else {
                let (at, angles) = unsafe { self.sight(base, i + 1, one) };
                (at, axes(angles)[0])
            };
            people[i] = Some(Person {
                mouth: mouth(&at, &facing),
                facing,
                radio: one.radio,
                pressed: self.presses(i, one),
                signal: one.signal,
            });
        }
        let moment = Moment {
            view: View {
                ear,
                forward,
                left,
                up,
            },
            people,
            me,
            pressed,
            volume: self.volume,
            loud: volumes::now(),
            headphones: self.headphones,
        };
        let things = due(&mut self.looked, LOOK).then(|| {
            let places: Vec<Vec3> = people.iter().flatten().map(|one| one.mouth).collect();
            unsafe { things::around(&mut self.names, &places) }
        });
        // Epic's room is of use only if everybody is in it.
        let mut all = self.people.iter().flatten();
        let epic = self.me.epic && all.all(|one| one.who.epic);
        let (microphone, plain) = if others {
            self.speech.listen(epic)
        } else {
            self.speech.rest();
            (None, false)
        };
        let crew = self.crew();
        *lock(&crew.shared().moment) = moment;
        crew.wish(|wishes| {
            wishes.on = true;
            wishes.microphone = microphone;
            wishes.plain = plain;
            if let Some(things) = things {
                wishes.things = things;
            }
        });
        if let Some(crew) = &self.crew {
            news.extend(self.speech.said(crew, pressed, stalled));
        }
        news
    }

    // Nobody is there to talk to.
    fn rest_quietly(&mut self) {
        let people = self.people;
        self.rest();
        self.people = people;
    }
}

// Where somebody has their radio, and whether they talk into it. Asked while the
// rest of this may be busy.
pub(super) fn radio(slot: usize) -> (Radio, bool) {
    let state = RADIOS[slot - 1].load(Ordering::Relaxed);
    let place = [Radio::Pocket, Radio::Right, Radio::Left]
        .into_iter()
        .find(|&place| place as u8 == state & 0x7F);
    (place.unwrap_or_default(), state & 0x80 != 0)
}

// Whether the player looks at this game and not at something else.
fn in_front() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> Ptr;
        fn GetWindowThreadProcessId(window: Ptr, process: *mut u32) -> u32;
    }
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &raw mut process) };
    process == std::process::id()
}

unsafe fn eyes(base: usize, player: Ptr) -> (Vec3, Vec3) {
    type Position = unsafe extern "thiscall" fn(Ptr, *mut Vec3) -> *mut Vec3;
    type Angles = unsafe extern "thiscall" fn(Ptr) -> *const Vec3;
    unsafe {
        let position: Position = std::mem::transmute(base + EYE_POSITION);
        let angles: Angles = std::mem::transmute(base + EYE_ANGLES);
        let mut at = [0.0; 3];
        position(player, &raw mut at);
        (at, *angles(player))
    }
}

unsafe fn buttons(base: usize) -> u32 {
    type Buttons = unsafe extern "thiscall" fn(Ptr, bool) -> u32;
    unsafe {
        let input = *((base + INPUT) as *const Ptr);
        if input.is_null() {
            return 0;
        }
        let get: Buttons = std::mem::transmute(method(input, BUTTONS));
        get(input, false)
    }
}

unsafe extern "thiscall" fn frame_stage(this: Ptr, stage: i32) {
    type Stage = unsafe extern "thiscall" fn(Ptr, i32);
    unsafe {
        let original: Stage = std::mem::transmute(ORIGINALS[0].load(Ordering::Acquire));
        original(this, stage);
        if stage == FRAME_START
            && let Some(base) = client_base()
        {
            badge::frame(base);
            outfit::frame(base);
            achievements::frame();
            let news = lock(&TALK).as_mut().map(|talk| talk.frame(base));
            // Sent without the lock, for the host's own words come right back.
            for news in news.into_iter().flatten() {
                match news {
                    News::Say(samples) => epic::voice::say(&samples),
                    News::Tell(data) if post::is_host() => told(HOST, &data),
                    News::Tell(data) => post::to_host(&data),
                }
            }
        }
    }
}

unsafe extern "thiscall" fn level_init(this: Ptr, name: Text) {
    type Init = unsafe extern "thiscall" fn(Ptr, Text);
    unsafe {
        if !name.is_null() {
            begin(&CStr::from_ptr(name).to_string_lossy(), post::places());
        }
        let original: Init = std::mem::transmute(ORIGINALS[1].load(Ordering::Acquire));
        original(this, name);
    }
}

unsafe extern "thiscall" fn level_shutdown(this: Ptr) {
    type Shutdown = unsafe extern "thiscall" fn(Ptr);
    if let Some(talk) = lock(&TALK).as_mut() {
        talk.rest();
    }
    unsafe {
        let original: Shutdown = std::mem::transmute(ORIGINALS[2].load(Ordering::Acquire));
        original(this);
    }
}

fn plain_name(map: &str) -> String {
    let map = map.replace('\\', "/").to_ascii_lowercase();
    let map = map.strip_prefix("maps/").unwrap_or(&map);
    map.strip_suffix(".bsp").unwrap_or(map).to_owned()
}

// A level begins to load. For several players it is needed in any case, so it is
// read while everything else is being loaded, too.
fn begin(map: &str, places: i32) {
    let level = Level {
        name: plain_name(map),
        folders: things::folders(),
    };
    let mut talk = lock(&TALK);
    let talk = talk.get_or_insert_with(Talk::new);
    talk.rest();
    talk.level = Some(level);
    talk.level_known = false;
    talk.names = things::Names::default();
    if session::is_coop(places) {
        talk.know_level();
    }
}

// Before any code of this goes away.
pub(crate) fn stop() {
    let talk = lock(&TALK).take();
    drop(talk);
}

// To the host, from somebody.
unsafe fn told(slot: usize, data: &[u8]) {
    if !player::slots().contains(&slot) {
        return;
    }
    if message::is_voice(data) {
        unsafe { post::to_guests(slot, slot, data) };
        if slot != HOST {
            heard(slot, data);
        }
        return;
    }
    match Message::unpack(data) {
        Some(Message::Me(who)) => lock(&IDS)[slot - 1] = who,
        Some(Message::Card(card)) => {
            unsafe { post::to_guests(slot, slot, data) };
            badge::know(slot, card);
        }
        Some(Message::Outfit(outfit)) => {
            unsafe { post::to_guests(slot, slot, data) };
            outfit::know(slot, outfit);
        }
        Some(Message::Go(to)) => unsafe { go::bring(slot, usize::from(to)) },
        Some(Message::Fetch(who)) => unsafe { go::bring(usize::from(who), slot) },
        _ => {}
    }
}

// To this computer, from the host or by way of them.
fn heard(slot: usize, data: &[u8]) {
    let message = Message::unpack(data);
    match message {
        Some(Message::Card(card)) => return badge::know(slot, card),
        Some(Message::Outfit(outfit)) => return outfit::know(slot, outfit),
        _ => {}
    }
    let mut talk = lock(&TALK);
    let Some(talk) = talk.as_mut() else { return };
    match message {
        Some(Message::People(people)) => talk.hear_of(people),
        Some(Message::Voice {
            number,
            sound,
            pressed,
            last,
        }) => talk.hear(slot, number, sound, pressed, last),
        _ => {}
    }
}

unsafe fn someone(slot: usize, player: Ptr) -> Someone {
    unsafe {
        let (mut eyes, [pitch, yaw, _]) = player::eyes(player);
        let aboard = ride::aboard(slot);
        if aboard && let Some(view) = player::from_handle(cameras::view(player)) {
            eyes = player::origin(view);
        }
        let (radio, pressed) = if player::alive(player) {
            radio::shown(slot)
        } else {
            (Radio::None, false)
        };
        Someone {
            eyes,
            angles: [pitch, yaw],
            radio,
            pressed,
            away: !aboard && !cameras::own_eyes(player),
            signal: signal::of(slot),
            who: lock(&IDS)[slot - 1],
        }
    }
}

// Called by the host's game all the time, also while it is paused.
pub(crate) fn tell() {
    if !due(&mut lock(&TOLD), TELL) {
        return;
    }
    let mut people = People::default();
    for (slot, player) in unsafe { player::everyone() } {
        people[slot - 1] = Some(unsafe { someone(slot, player) });
    }
    for (who, one) in lock(&IDS).iter_mut().zip(&people) {
        if one.is_none() {
            *who = Who::default();
        }
    }
    if people.iter().all(Option::is_none) {
        return;
    }
    unsafe { post::to_guests(HOST, HOST, &Message::People(people).pack()) };
    if let Some(talk) = lock(&TALK).as_mut() {
        talk.hear_of(people);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_and_up_are_where_they_should_be() {
        let near = |a: Vec3, b: Vec3| assert!(apart(&a, &b) < 1e-5, "{a:?} {b:?}");
        let [forward, left, up] = axes([0.0; 3]);
        near(forward, [1.0, 0.0, 0.0]);
        near(left, [0.0, 1.0, 0.0]);
        near(up, [0.0, 0.0, 1.0]);
        // Looking down, and to the left.
        let [forward, left, up] = axes([90.0, 0.0, 0.0]);
        near(forward, [0.0, 0.0, -1.0]);
        near(left, [0.0, 1.0, 0.0]);
        near(up, [1.0, 0.0, 0.0]);
        let [forward, left, _] = axes([0.0, 90.0, 0.0]);
        near(forward, [0.0, 1.0, 0.0]);
        near(left, [-1.0, 0.0, 0.0]);
        // The head tilted to the right.
        let [_, left, up] = axes([0.0, 0.0, 90.0]);
        near(left, [0.0, 0.0, 1.0]);
        near(up, [0.0, -1.0, 0.0]);
    }

    #[test]
    fn maps_have_one_name() {
        for name in [
            "maps/infra_c2_m1.bsp",
            "infra_c2_m1",
            "maps\\INFRA_C2_M1.bsp",
        ] {
            assert_eq!(plain_name(name), "infra_c2_m1");
        }
    }

    #[test]
    fn someone_walks_from_one_report_to_the_next() {
        let at = |x: f32| Someone {
            eyes: [x, 0.0, 0.0],
            ..Someone::default()
        };
        assert_eq!(between(Some(&at(0.0)), &at(10.0), 0.5)[0], 5.0);
        assert_eq!(between(Some(&at(0.0)), &at(10.0), 3.0)[0], 10.0);
        // Put somewhere else.
        assert_eq!(between(Some(&at(0.0)), &at(900.0), 0.5)[0], 900.0);
        assert_eq!(between(None, &at(10.0), 0.5)[0], 10.0);
    }
}
