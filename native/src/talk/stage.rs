//! Everything that is heard of the players: takes each voice from its stream,
//! sends it through the air and from radio to radio, and mixes it all. The game
//! says where everybody is, one thread follows the sound through the map, and
//! another one plays.

use super::clean::Leveller;
use super::dsp::{Biquad, RATE};
use super::hulls::Vec3;
use super::matter;
use super::mixer::{Layout, Mixer, Place, View, Voice};
use super::rooms::{Echo, Rooms, Route, Speaker, UNIT, Way};
use super::stream::Stream;
use super::tail::{BLOCK, Spinner};
use super::trace::{Crossing, Scene, along, length, less};
use super::wireless::{Button, Carrier, FREE, Link, Receiver, Sender, WORST};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub(crate) const PLAYERS: usize = 4;
const OWN_RADIO: u32 = 100;
const EASE: f32 = 0.035;

/// Where somebody's walkie-talkie is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Radio {
    #[default]
    None,
    Pocket,
    Right,
    Left,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Signal {
    #[default]
    Clear,
    Light,
    Weak,
    Barely,
}

impl Signal {
    pub const ALL: [Self; 4] = [Self::Clear, Self::Light, Self::Weak, Self::Barely];

    fn most(self) -> f32 {
        [FREE, 13.0, 7.0, 4.0][self as usize]
    }

    fn sway(self) -> f32 {
        [0.0, 1.5, 2.5, 2.5][self as usize]
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Person {
    pub mouth: Vec3,
    pub facing: Vec3,
    pub radio: Radio,
    // Whether the button of the radio is down.
    pub pressed: bool,
    pub signal: Signal,
}

/// How things are, as the game said last.
#[derive(Clone, Debug)]
pub(crate) struct Moment {
    pub view: View,
    pub people: [Option<Person>; PLAYERS],
    pub me: usize,
    // Whether the button of this player's own radio is down.
    pub pressed: bool,
    pub volume: f32,
    pub loud: [f32; 2],
    pub headphones: bool,
}

impl Default for Moment {
    fn default() -> Self {
        Self {
            view: View {
                ear: [0.0; 3],
                forward: [1.0, 0.0, 0.0],
                left: [0.0, 1.0, 0.0],
                up: [0.0, 0.0, 1.0],
            },
            people: [None; PLAYERS],
            me: 0,
            pressed: false,
            volume: 0.0,
            loud: [1.0; 2],
            headphones: true,
        }
    }
}

/// How well two radios receive each other: decibels over the noise, and how
/// free the way between them is.
type Reach = (f32, f32);

/// What the threads tell each other.
#[derive(Default)]
pub(crate) struct Shared {
    pub moment: Mutex<Moment>,
    pub scene: Mutex<Option<Arc<Scene>>>,
    pub streams: [Mutex<Stream>; PLAYERS],
    // This player's own voice, for its echo, and by how much that comes late.
    pub own: Mutex<VecDeque<f32>>,
    pub behind: AtomicU32,
    // The last one is for the sound of this player's own radio.
    places: Mutex<[Place; PLAYERS + 1]>,
    reaches: Mutex<[[Reach; PLAYERS]; PLAYERS]>,
    // Who was heard lately, in blocks since.
    silent: [AtomicU32; PLAYERS],
}

impl Shared {
    // Blocks since anybody was heard.
    pub fn quiet(&self) -> u32 {
        let silent = self
            .silent
            .iter()
            .map(|since| since.load(Ordering::Relaxed));
        silent.min().unwrap_or(0)
    }
}

impl Default for Stream {
    fn default() -> Self {
        Self::new()
    }
}

// Whatever another thread did while it held a lock, what it left is still good.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// The part that plays.
pub(crate) struct Stage {
    mixer: Mixer,
    levellers: [Leveller; PLAYERS],
    senders: [Sender; PLAYERS],
    receivers: [Receiver; PLAYERS],
    muffled: [[Biquad; 2]; PLAYERS],
    button: Button,
    near: Place,
    places: [Place; PLAYERS + 1],
    reaches: [[Reach; PLAYERS]; PLAYERS],
    signals: [(f32, f32); PLAYERS],
    blocks: u32,
    loud: [f32; 2],
}

impl Stage {
    pub fn new() -> Self {
        Self {
            mixer: Mixer::new(),
            levellers: std::array::from_fn(|_| Leveller::new()),
            senders: std::array::from_fn(|i| Sender::new(i as u32)),
            receivers: std::array::from_fn(|i| Receiver::new(i as u32)),
            muffled: [[Biquad::low_pass(2000.0, 0.7), Biquad::high_pass(300.0, 0.7)]; PLAYERS],
            button: Button::new(),
            near: Place {
                routes: vec![open_way()],
                ring: None,
            },
            places: Default::default(),
            reaches: [[(0.0, 0.0); PLAYERS]; PLAYERS],
            signals: [(FREE, 0.0); PLAYERS],
            blocks: 0,
            loud: [1.0; 2],
        }
    }

    // One block for so many channels.
    pub fn render(&mut self, shared: &Shared, layout: &Layout, channels: usize, out: &mut [f32]) {
        let moment = lock(&shared.moment).clone();
        let me = moment.me.min(PLAYERS - 1);
        if let Ok(places) = shared.places.try_lock() {
            self.places.clone_from(&places);
            self.near.ring.clone_from(&places[PLAYERS].ring);
        }
        if let Ok(reaches) = shared.reaches.try_lock() {
            self.reaches = *reaches;
        }
        let mut voices = [[0.0f32; BLOCK]; PLAYERS];
        let mut pressed = [false; PLAYERS];
        for i in 0..PLAYERS {
            if i == me {
                let mut own = lock(&shared.own);
                // More than this would only make the echo later.
                let extra = own.len().saturating_sub(6 * BLOCK);
                own.drain(..extra);
                if own.len() >= BLOCK {
                    for (x, y) in voices[i].iter_mut().zip(own.drain(..BLOCK)) {
                        *x = y;
                    }
                }
                pressed[i] = moment.pressed;
            } else {
                // The host's word for it and the voice itself come on their own.
                let known = moment.people[i].is_some_and(|person| person.pressed);
                pressed[i] = lock(&shared.streams[i]).play(&mut voices[i]) || known;
            }
            self.levellers[i].run(&mut voices[i]);
            let heard = voices[i].iter().any(|x| x.abs() > 1e-5) || pressed[i];
            let since = shared.silent[i].load(Ordering::Relaxed);
            let since = if heard { 0 } else { since.saturating_add(1) };
            shared.silent[i].store(since, Ordering::Relaxed);
        }
        let worn = *layout == Layout::Headphones;
        let radios = self.radios(&moment, me, worn, &voices, pressed);
        self.mix(shared, &moment, me, voices, &radios, layout, channels, out);
    }

    // What comes out of everybody's walkie-talkie.
    fn radios(
        &mut self,
        moment: &Moment,
        me: usize,
        worn: bool,
        voices: &[[f32; BLOCK]; PLAYERS],
        pressed: [bool; PLAYERS],
    ) -> [[f32; BLOCK]; PLAYERS] {
        let people = &moment.people;
        self.blocks = self.blocks.wrapping_add(1);
        for ((most, sway), person) in self.signals.iter_mut().zip(people) {
            let signal = person.map_or(Signal::Clear, |person| person.signal);
            *most += (signal.most() - *most) * EASE;
            *sway += (signal.sway() - *sway) * EASE;
        }
        let carriers: [Option<Carrier>; PLAYERS] = std::array::from_fn(|i| {
            let mut spoken = [0.0; BLOCK];
            // Whoever stands next to somebody else hears themselves out of that
            // one's radio too. Out of speakers it would go back into the
            // microphone.
            if let Some(person) = people[i].filter(|_| i != me || worn) {
                spoken = voices[i];
                for (k, other) in people
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| *k != i && *k != me)
                {
                    let Some(other) = other else {
                        continue;
                    };
                    // The microphone is a hand away from the one who talks, but
                    // it hears whoever else is there.
                    let metres = length(less(other.mouth, person.mouth)) * UNIT;
                    let share = (0.1 / metres.max(0.3)).min(0.3);
                    for (x, y) in spoken.iter_mut().zip(&voices[k]) {
                        *x += y * share;
                    }
                }
            }
            let has = people[i].is_some_and(|person| person.radio != Radio::None);
            self.senders[i].send(&spoken, pressed[i] && has)
        });
        std::array::from_fn(|i| {
            let mut out = [0.0; BLOCK];
            let Some(person) = people[i].filter(|person| person.radio != Radio::None) else {
                return out;
            };
            let mut heard = Vec::new();
            for (k, carrier) in carriers.iter().enumerate() {
                if let (Some(carrier), Some(other)) = (carrier, &people[k])
                    && k != i
                {
                    let (strength, open) = self.reaches[i][k];
                    let [from, to] = [other, &person].map(|one| one.mouth.map(|x| x * UNIT));
                    let (most, sway) = if self.signals[i].0 < self.signals[k].0 {
                        self.signals[i]
                    } else {
                        self.signals[k]
                    };
                    let most = most + sway * swaying(self.blocks, i + k);
                    let pair = (i * PLAYERS + k) as u32;
                    let link = Link::new(pair, strength, open, most, from, to);
                    heard.push((k as u32, carrier, link));
                }
            }
            self.receivers[i].receive(&heard, &mut out);
            if person.radio == Radio::Pocket {
                for x in &mut out {
                    let low = self.muffled[i]
                        .iter_mut()
                        .fold(*x, |x, filter| filter.next(x));
                    *x = 0.75 * low + 0.12 * *x;
                }
                self.muffled[i].iter_mut().for_each(Biquad::settle);
            }
            out
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn mix(
        &mut self,
        shared: &Shared,
        moment: &Moment,
        me: usize,
        mut voices: [[f32; BLOCK]; PLAYERS],
        radios: &[[f32; BLOCK]; PLAYERS],
        layout: &Layout,
        channels: usize,
        out: &mut [f32],
    ) {
        let view = &moment.view;
        let mut own = [0.0; BLOCK];
        self.button.play(moment.pressed, &mut own);
        let from = std::mem::replace(&mut self.loud, moment.loud);
        let [voice_at, radio_at] = [0, 1].map(|k| {
            let step = (moment.loud[k] - from[k]) / BLOCK as f32;
            move |i: usize| from[k] + step * (i + 1) as f32
        });
        for (i, (x, y)) in own.iter_mut().zip(&radios[me]).enumerate() {
            *x = (*x + y) * radio_at(i);
        }
        for (i, voice) in voices.iter_mut().enumerate() {
            for (at, x) in voice.iter_mut().enumerate() {
                let radio = if i == me {
                    own[at]
                } else {
                    radios[i][at] * radio_at(at)
                };
                *x = *x * voice_at(at) + radio;
            }
        }
        let mut all = Vec::new();
        for (i, person) in moment.people.iter().enumerate() {
            let Some(person) = person else {
                continue;
            };
            // One's own echo out of speakers would go back into the microphone.
            if i == me && *layout != Layout::Headphones {
                continue;
            }
            all.push(Voice {
                speaker: Speaker {
                    id: i as u32,
                    mouth: person.mouth,
                    facing: person.facing,
                },
                place: &self.places[i],
                dry: &voices[i],
                round: false,
                behind: if i == me {
                    shared.behind.load(Ordering::Relaxed) as f32
                } else {
                    0.0
                },
            });
        }
        // In the hand it is before the face, and otherwise at the hip.
        let radio = moment.people[me].map_or(Radio::None, |person| person.radio);
        let (ahead, left, up) = match radio {
            Radio::Right => (0.75, -0.42, -0.28),
            Radio::Left => (0.75, 0.42, -0.28),
            _ => (0.15, -0.35, -0.8),
        };
        let place = along(view.ear, view.forward, ahead / UNIT);
        let place = along(along(place, view.left, left / UNIT), view.up, up / UNIT);
        all.push(Voice {
            speaker: Speaker {
                id: OWN_RADIO,
                mouth: place,
                facing: view.forward,
            },
            place: &self.near,
            dry: &own,
            round: true,
            behind: 0.0,
        });
        self.mixer
            .render(view, &all, layout, moment.volume, channels, out);
    }
}

// Straight through the air, with nothing in between.
fn open_way() -> Route {
    Route {
        key: 0,
        way: Way::Straight,
        gains: [1.0; 8],
    }
}

/// The part that follows sound through the map.
pub(crate) struct Surveyor {
    rooms: Rooms,
    spinner: Spinner,
    played: [Option<(Echo, u32)>; PLAYERS],
    round: u32,
    lines: Vec<Crossing>,
}

impl Surveyor {
    pub fn new(helpers: usize) -> Self {
        Self {
            rooms: Rooms::new(helpers),
            spinner: Spinner::new(),
            played: Default::default(),
            round: 0,
            lines: Vec::new(),
        }
    }

    // Goes over everything once, which takes a little longer than `time`.
    pub fn survey(&mut self, shared: &Shared, time: Duration, most: usize) {
        let moment = lock(&shared.moment).clone();
        let Some(scene) = lock(&shared.scene).clone() else {
            // Nothing is known about this place, so it is an open field.
            *lock(&shared.places) = std::array::from_fn(|i| Place {
                routes: if i == moment.me || i == PLAYERS {
                    Vec::new()
                } else {
                    vec![open_way()]
                },
                ring: None,
            });
            self.played = Default::default();
            return;
        };
        self.round = self.round.wrapping_add(1);
        let mut speakers = Vec::new();
        for (i, person) in moment.people.iter().enumerate() {
            if let Some(person) = person {
                speakers.push(Speaker {
                    id: i as u32,
                    mouth: person.mouth,
                    facing: person.facing,
                });
            }
        }
        let reaches = self.reaches(&scene, &moment);
        *lock(&shared.reaches) = reaches;
        let ear = moment.view.ear;
        for heard in self.rooms.listen(&scene, ear, &speakers, time, most) {
            let i = heard.id as usize;
            let calm = heard.echo.calmer();
            let mine = i == moment.me;
            let mut routes = heard.routes;
            if mine {
                routes.retain(|route| matches!(route.way, Way::Mirror { .. }));
            }
            lock(&shared.places)[i].routes = routes;
            // An echo takes a while to make, so only one that is needed or that
            // has changed is made.
            let quiet = shared.silent[i].load(Ordering::Relaxed) > 300;
            let old = self.played[i].as_ref();
            let wanted = old.is_none_or(|(echo, round)| {
                let age = self.round.wrapping_sub(*round);
                let off = differ(echo, &calm);
                off > 0.12 && age >= if quiet { 15 } else { 2 } || off > 0.04 && age > 40
            });
            if wanted {
                let sooner = if mine {
                    shared.behind.load(Ordering::Relaxed)
                } else {
                    0
                };
                let ring = self.spinner.spin(&calm, heard.id, sooner as usize);
                lock(&shared.places)[i].ring = Some(Arc::new(ring));
                if mine {
                    let ring = self.spinner.spin(&calm, OWN_RADIO, 0);
                    lock(&shared.places)[PLAYERS].ring = Some(Arc::new(ring));
                }
                self.played[i] = Some((calm, self.round));
            }
        }
        for (i, person) in moment.people.iter().enumerate() {
            if person.is_none() {
                self.played[i] = None;
                lock(&shared.places)[i] = Place::default();
            }
        }
    }

    // How well the radios reach each other through whatever is between them.
    fn reaches(&mut self, scene: &Scene, moment: &Moment) -> [[Reach; PLAYERS]; PLAYERS] {
        let mut all = [[(38.0, 1.0); PLAYERS]; PLAYERS];
        for i in 0..PLAYERS {
            for k in 0..i {
                let (Some(one), Some(two)) = (&moment.people[i], &moment.people[k]) else {
                    continue;
                };
                scene.crossings(one.mouth, two.mouth, &mut self.lines);
                let mut walls = 0.0;
                for line in &self.lines {
                    walls += matter::of(line.matter).shields((line.leaves - line.enters) * UNIT);
                }
                let metres = length(less(one.mouth, two.mouth)) * UNIT;
                // There is always another way for a part of it.
                let strength =
                    38.0 - 10.0 * (metres.max(5.0) / 5.0).log10() - f32::min(walls, 24.0);
                let open = 1.0 / (1.0 + walls * 0.4);
                all[i][k] = (strength.max(WORST), open);
                all[k][i] = all[i][k];
            }
        }
        all
    }
}

fn swaying(blocks: u32, pair: usize) -> f32 {
    let at = blocks as f32 * BLOCK as f32 / RATE as f32 + pair as f32 * 7.3;
    let wave = |hertz: f32| (2.0 * std::f32::consts::PI * hertz * at).sin();
    (wave(0.37) + wave(1.13) + wave(2.9)) / 3.0
}

// How much one echo is unlike another one, as a part of its energy.
fn differ(a: &Echo, b: &Echo) -> f32 {
    let (mut off, mut all) = (0.0, 1e-12);
    let none = [0.0; 8];
    let mut i = 0;
    // Sums over 16 ms say more than single steps, which are partly chance.
    while i < a.energy.len().max(b.energy.len()) {
        for band in [1, 3, 4, 5] {
            let sum = |echo: &Echo| -> f32 {
                (i..i + 4)
                    .map(|k| echo.energy.get(k).unwrap_or(&none)[band])
                    .sum()
            };
            let (x, y) = (sum(a), sum(b));
            off += (x - y).abs();
            all += x.max(y);
        }
        i += 4;
    }
    off / all
}

const _: () = assert!(RATE == 48_000);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::dsp::rms;
    use crate::talk::stream::Piece;

    fn person(mouth: Vec3) -> Option<Person> {
        Some(Person {
            mouth,
            facing: [1.0, 0.0, 0.0],
            radio: Radio::Right,
            pressed: false,
            signal: Signal::Clear,
        })
    }

    #[test]
    fn a_far_player_is_heard_on_the_radio_alone() {
        let shared = Shared::default();
        {
            let mut moment = lock(&shared.moment);
            moment.people = [person([0.0; 3]), person([9000.0, 0.0, 0.0]), None, None];
            moment.volume = 1.0;
        }
        lock(&shared.reaches)[0][1] = (30.0, 1.0);
        let mut stage = Stage::new();
        let mut levels = Vec::new();
        for block in 0..300u32 {
            if block % 2 == 0 && block < 160 {
                let sound = (0..1024).map(|i| {
                    let at = (block * 512 + i) as f32 / RATE as f32;
                    0.1 * (2.0 * std::f32::consts::PI * 700.0 * at).sin()
                });
                let pressed = (40..120).contains(&block);
                let piece = Piece::Samples(sound.collect());
                lock(&shared.streams[1]).push(block / 2, piece, pressed, block == 158);
            }
            let mut out = [0.0; 2 * BLOCK];
            stage.render(&shared, &Layout::Headphones, 2, &mut out);
            levels.push(rms(&out));
        }
        let level = |from: usize, to: usize| {
            (levels[from..to].iter().map(|x| x * x).sum::<f32>() / (to - from) as f32).sqrt()
        };
        // 230 metres away there is hardly anything without the radio.
        assert!(level(20, 38) < 0.004, "{}", level(20, 38));
        assert!(level(70, 120) > 0.05, "{}", level(70, 120));
        assert!(level(230, 300) < 0.004, "{}", level(230, 300));
    }

    #[test]
    fn the_button_is_heard_by_whoever_presses_it() {
        let shared = Shared::default();
        lock(&shared.moment).people[0] = person([0.0; 3]);
        lock(&shared.moment).volume = 1.0;
        let mut stage = Stage::new();
        let mut out = [0.0; 2 * BLOCK];
        let mut level = |blocks: usize| {
            let mut sum = 0.0;
            for _ in 0..blocks {
                stage.render(&shared, &Layout::Headphones, 2, &mut out);
                sum += rms(&out) / blocks as f32;
            }
            sum
        };
        assert_eq!(level(10), 0.0);
        lock(&shared.moment).pressed = true;
        assert!(level(17) > 0.01);
        assert!(level(30) < 0.005);
        lock(&shared.moment).pressed = false;
        assert!(level(17) > 0.01);
    }

    #[test]
    fn voices_and_radios_have_volumes_of_their_own() {
        let level = |away: f32, pressed: bool, loud: [f32; 2]| {
            let shared = Shared::default();
            {
                let mut moment = lock(&shared.moment);
                moment.people = [person([0.0; 3]), person([away, 0.0, 0.0]), None, None];
                moment.volume = 1.0;
                moment.loud = loud;
            }
            lock(&shared.reaches)[0][1] = (30.0, 1.0);
            lock(&shared.places)[1].routes = vec![open_way()];
            let mut stage = Stage::new();
            let (mut sum, mut out) = (0.0, [0.0; 2 * BLOCK]);
            for block in 0..160u32 {
                if block % 2 == 0 {
                    let sound = (0..1024).map(|i| {
                        let at = (block * 512 + i) as f32 / RATE as f32;
                        0.1 * (2.0 * std::f32::consts::PI * 700.0 * at).sin()
                    });
                    let piece = Piece::Samples(sound.collect());
                    lock(&shared.streams[1]).push(block / 2, piece, pressed, false);
                }
                stage.render(&shared, &Layout::Headphones, 2, &mut out);
                sum += if block > 60 { rms(&out) / 99.0 } else { 0.0 };
            }
            sum
        };
        let near = |loud| level(200.0, false, loud);
        let far = |loud| level(9000.0, true, loud);
        assert!((near([0.5, 1.0]) / near([1.0, 1.0]) - 0.5).abs() < 0.05);
        assert!((near([1.0, 0.0]) / near([1.0, 1.0]) - 1.0).abs() < 0.05);
        assert!((far([1.0, 0.5]) / far([1.0, 1.0]) - 0.5).abs() < 0.1);
        assert!(far([0.0, 1.0]) > 0.9 * far([1.0, 1.0]));
        assert!(near([0.0, 1.0]) < 1e-4);
    }

    #[test]
    fn both_can_talk_over_the_radio_at_once() {
        let level = |pressed: bool| {
            let shared = Shared::default();
            {
                let mut moment = lock(&shared.moment);
                moment.people = [person([0.0; 3]), person([9000.0, 0.0, 0.0]), None, None];
                moment.volume = 1.0;
                moment.pressed = pressed;
            }
            lock(&shared.reaches)[0][1] = (30.0, 1.0);
            let mut stage = Stage::new();
            let mut all = Vec::new();
            for block in 0..160u32 {
                if block % 2 == 0 {
                    let sound = (0..1024).map(|i| {
                        let at = (block * 512 + i) as f32 / RATE as f32;
                        0.1 * (2.0 * std::f32::consts::PI * 700.0 * at).sin()
                    });
                    let piece = Piece::Samples(sound.collect());
                    lock(&shared.streams[1]).push(block / 2, piece, true, false);
                }
                let mut out = [0.0; 2 * BLOCK];
                stage.render(&shared, &Layout::Headphones, 2, &mut out);
                if block >= 80 {
                    all.extend(out);
                }
            }
            rms(&all)
        };
        let (listens, talks) = (level(false), level(true));
        assert!(listens > 0.05, "{listens}");
        assert!((talks / listens - 1.0).abs() < 0.1, "{listens} {talks}");
    }

    #[test]
    fn a_player_hears_themselves_out_of_a_radio_nearby() {
        // How loud it is while the button is down, with something said or not.
        let level = |says: bool, metres: f32, layout: &Layout| {
            let shared = Shared::default();
            {
                let mut moment = lock(&shared.moment);
                moment.people = [
                    person([0.0; 3]),
                    person([metres / UNIT, 0.0, 0.0]),
                    None,
                    None,
                ];
                moment.volume = 1.0;
                moment.pressed = true;
            }
            lock(&shared.reaches)[1][0] = (35.0, 1.0);
            lock(&shared.places)[1].routes = vec![open_way()];
            let mut stage = Stage::new();
            let mut all = Vec::new();
            for block in 0..150 {
                let sound = (0..BLOCK).map(|i| {
                    let at = (block * BLOCK + i) as f32 / RATE as f32;
                    0.1 * (2.0 * std::f32::consts::PI * 700.0 * at).sin()
                });
                if says {
                    lock(&shared.own).extend(sound);
                }
                let mut out = [0.0; 2 * BLOCK];
                stage.render(&shared, layout, 2, &mut out);
                if block >= 60 {
                    all.extend(out);
                }
            }
            rms(&all)
        };
        let near = level(true, 2.0, &Layout::Headphones);
        assert!(near > 0.02, "{near}");
        assert!(near > 5.0 * level(false, 2.0, &Layout::Headphones));
        assert!(near > 5.0 * level(true, 100.0, &Layout::Headphones));
        let speakers = Layout::Speakers(vec![(0, -0.5), (1, 0.5)]);
        let through = level(true, 2.0, &speakers) - level(false, 2.0, &speakers);
        assert!(through.abs() < 0.001, "{through}");
    }
}
