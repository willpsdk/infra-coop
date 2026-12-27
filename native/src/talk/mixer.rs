//! Puts every voice where it is: each way that sound takes to the listener is
//! played with its own delay, strength and direction, for two ears or for the
//! speakers there are, and the echo of the room around it all.

use super::dsp::{BANDS, Bands, Delay, Octaves, RATE, SPEED};
use super::head::{Head, RADIUS, TAPS};
use super::hulls::Vec3;
use super::matter;
use super::rooms::{Route, Speaker, UNIT, Way, mouth};
use super::tail::{BLOCK, Ring, SIDES, Tail};
use super::trace::{along, dot, length, less, unit};
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_4, PI, SQRT_2};
use std::sync::Arc;

// A voice is as loud as it was recorded from so many metres.
const NEAR: f32 = 2.0;
const NEAREST: f32 = 0.45;
// How much of the way to where something is now is gone in each block.
const GLIDE: f32 = 0.2;
// Units that nobody covers in a block without being put there.
const JUMP: f32 = 120.0;
const LONGEST: usize = 4 * RATE;

/// Where the listener is and which way the head is turned.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View {
    pub ear: Vec3,
    pub forward: Vec3,
    pub left: Vec3,
    pub up: Vec3,
}

/// What it is heard with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Layout {
    Headphones,
    // The channel of each speaker, and how far to the right of the front it
    // stands, from the back left all the way around.
    Speakers(Vec<(usize, f32)>),
}

/// How one voice gets to the listener.
#[derive(Clone, Default)]
pub(crate) struct Place {
    pub routes: Vec<Route>,
    pub ring: Option<Arc<Ring>>,
}

pub(crate) struct Voice<'a> {
    pub speaker: Speaker,
    pub place: &'a Place,
    pub dry: &'a [f32],
    // Something that is as loud to all sides, such as a radio.
    pub round: bool,
    // How many samples too late it is anyway, for the listener's own voice.
    // Whatever would have been back before that is left out.
    pub behind: f32,
}

/// One way of a sound that is being played.
struct Playing {
    key: u64,
    way: Way,
    gains: Bands,
    level: f32,
    leaving: bool,
    // The voice stays here while this one fades, after somebody was moved.
    frozen: Option<(Vec3, f32, f32)>,
    delays: [f32; 2],
    taps: [[f32; TAPS]; 2],
    past: [[f32; TAPS - 1]; 2],
    octaves: Octaves,
    states: [[[f32; 2]; BANDS - 1]; 2],
    pans: Vec<f32>,
    fresh: bool,
}

struct Source {
    delay: Delay,
    mouth: Vec3,
    facing: Vec3,
    playing: Vec<Playing>,
    tail: Tail,
    ring: Option<Arc<Ring>>,
    // Blocks since anything was said, and since it was last asked for.
    quiet: usize,
    unused: usize,
}

pub(crate) struct Mixer {
    head: Head,
    sources: HashMap<u32, Source>,
    view: Option<View>,
    left: Vec3,
    ring: [Vec<f32>; SIDES],
    // The filters that turn the echo into what two ears hear of it.
    states: [[f32; 2]; 2],
    volume: f32,
    gain: f32,
}

// The part of a block that has gone by.
fn part(i: usize) -> f32 {
    (i + 1) as f32 / BLOCK as f32
}

// Runs samples through a filter, the first ones being from before the block.
fn convolve(taps: &[f32; TAPS], samples: &[f32], out: &mut [f32; BLOCK]) {
    for (k, tap) in taps.iter().enumerate() {
        if tap.abs() < 1e-7 {
            continue;
        }
        let from = &samples[TAPS - 1 - k..][..BLOCK];
        for (x, y) in out.iter_mut().zip(from) {
            *x += tap * y;
        }
    }
}

impl Playing {
    fn new(route: &Route) -> Self {
        Self {
            key: route.key,
            way: route.way,
            gains: route.gains,
            level: 0.0,
            leaving: false,
            frozen: None,
            delays: [0.0; 2],
            taps: [[0.0; TAPS]; 2],
            past: [[0.0; TAPS - 1]; 2],
            octaves: Octaves::default(),
            states: [[[0.0; 2]; BANDS - 1]; 2],
            pans: Vec::new(),
            fresh: true,
        }
    }

    // Goes on as the same way, a little different.
    fn steer(&mut self, route: &Route) {
        for (now, new) in self.gains.iter_mut().zip(&route.gains) {
            *now += (new - *now) * 0.12;
        }
        let slide = |a: Vec3, b: Vec3| along(a, less(b, a), 0.1);
        self.way = match (self.way, route.way) {
            (
                Way::Corner {
                    first,
                    last,
                    between,
                },
                Way::Corner {
                    first: to_first,
                    last: to_last,
                    between: to_between,
                },
            ) => Way::Corner {
                first: slide(first, to_first),
                last: slide(last, to_last),
                between: between + (to_between - between) * 0.1,
            },
            (_, new) => new,
        };
    }
}

impl Source {
    fn new(speaker: &Speaker) -> Self {
        Self {
            delay: Delay::new(LONGEST),
            mouth: speaker.mouth,
            facing: speaker.facing,
            playing: Vec::new(),
            tail: Tail::new(),
            ring: None,
            quiet: LONGEST,
            unused: 0,
        }
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            head: Head::new(),
            sources: HashMap::new(),
            view: None,
            left: [0.0, 1.0, 0.0],
            ring: std::array::from_fn(|_| vec![0.0; BLOCK]),
            states: [[0.0; 2]; 2],
            volume: 0.0,
            gain: 1.0,
        }
    }

    // One block for `channels` channels, one sample of each after the other.
    pub fn render(
        &mut self,
        view: &View,
        voices: &[Voice],
        layout: &Layout,
        volume: f32,
        channels: usize,
        out: &mut [f32],
    ) {
        out.fill(0.0);
        let mut now = *view;
        if let Some(last) = &self.view
            && length(less(view.ear, last.ear)) < JUMP
        {
            now.ear = along(last.ear, less(view.ear, last.ear), 0.5);
        }
        let view = now;
        self.view = Some(view);
        for source in self.sources.values_mut() {
            source.unused += 1;
        }
        for side in &mut self.ring {
            side.fill(0.0);
        }
        let mut mix = vec![[0.0f32; BLOCK]; channels.max(2)];
        for voice in voices {
            let source = self.sources.entry(voice.speaker.id);
            let source = source.or_insert_with(|| Source::new(&voice.speaker));
            source.unused = 0;
            source.follow(voice);
            source.delay.write(voice.dry);
            if voice.dry.iter().any(|x| x.abs() > 1e-6) {
                source.quiet = 0;
            } else {
                source.quiet = source.quiet.saturating_add(BLOCK);
            }
            if source.quiet < LONGEST {
                source.straight(&self.head, &view, voice, layout, &mut mix);
            }
            if let Some(ring) = &voice.place.ring
                && source.tail.settled()
                && source
                    .ring
                    .as_ref()
                    .is_none_or(|old| !Arc::ptr_eq(old, ring))
            {
                source.ring = Some(ring.clone());
                source.tail.change(ring.clone());
            }
            source.tail.run(voice.dry, &mut self.ring);
        }
        // Whoever left is forgotten once all is quiet.
        self.sources.retain(|_, source| source.unused < 400);
        self.echo(&view, layout, &mut mix);
        self.finish(&mix, volume, channels, out);
    }

    fn echo(&mut self, view: &View, layout: &Layout, mix: &mut [[f32; BLOCK]]) {
        let [all, north, west] = &self.ring;
        let (from, to) = (self.left, view.left);
        self.left = to;
        match layout {
            Layout::Headphones => {
                // Around a head, low sounds from all sides are the same at both
                // ears, and high ones have nothing to do with each other.
                let edge = 3f32.sqrt() * SPEED / (1.5 * RADIUS);
                let k = edge / (0.5 * edge / RATE as f32).tan();
                let scale = 1.0 / (SQRT_2 * k + edge);
                let pole = (edge - SQRT_2 * k) * scale;
                let (b0, b1) = ((k + edge) * scale, (edge - k) * scale);
                let side = 3f32.sqrt() * k * scale;
                let [mut middle, mut across] = self.states;
                let [left, right, ..] = mix else {
                    return;
                };
                for i in 0..BLOCK {
                    let t = part(i);
                    let turn = [
                        from[0] + (to[0] - from[0]) * t,
                        from[1] + (to[1] - from[1]) * t,
                    ];
                    let y = north[i] * turn[0] + west[i] * turn[1];
                    let a = b0 * all[i] + b1 * middle[0] - pole * middle[1];
                    middle = [all[i], a];
                    let b = side * (y - across[0]) - pole * across[1];
                    across = [y, b];
                    left[i] += a + b;
                    right[i] += a - b;
                }
                let calm = |[x, y]: [f32; 2]| [x, if y.abs() < 1e-20 { 0.0 } else { y }];
                self.states = [calm(middle), calm(across)];
            }
            Layout::Speakers(speakers) => {
                let share = 1.0 / (speakers.len().max(1) as f32).sqrt();
                for &(channel, angle) in speakers {
                    let Some(out) = mix.get_mut(channel) else {
                        continue;
                    };
                    let (sin, cos) = angle.sin_cos();
                    let way = |axis: usize| view.forward[axis] * cos - to[axis] * sin;
                    let way = [way(0), way(1)];
                    for (i, x) in out.iter_mut().enumerate() {
                        *x += share * (all[i] + north[i] * way[0] + west[i] * way[1]);
                    }
                }
            }
        }
    }

    // Makes sure that nothing is louder than the loudest there is.
    fn finish(&mut self, mix: &[[f32; BLOCK]], volume: f32, channels: usize, out: &mut [f32]) {
        let volume_step = (volume - self.volume) / BLOCK as f32;
        let most = mix
            .iter()
            .flatten()
            .fold(0.0f32, |most, x| most.max(x.abs()));
        let most = most * volume.max(self.volume);
        let goal = if most > 0.8 { 0.8 / most } else { 1.0 };
        // Down at once, and up again over half a second.
        let gain = if goal < self.gain {
            goal
        } else {
            self.gain + (goal - self.gain) * 0.02
        };
        for i in 0..BLOCK {
            let volume = self.volume + volume_step * (i + 1) as f32;
            let gain = (self.gain + (gain - self.gain) * (4.0 * part(i)).min(1.0)) * volume;
            for channel in 0..channels {
                let x = mix.get(channel).map_or(0.0, |samples| samples[i]) * gain;
                // Rounds off what still sticks out.
                let over = (x.abs() - 0.8).max(0.0);
                let x = if over > 0.0 {
                    x.signum() * (0.8 + 0.2 * (over * 5.0).tanh())
                } else {
                    x
                };
                if let Some(out) = out.get_mut(i * channels + channel) {
                    *out = if x.is_finite() { x } else { 0.0 };
                }
            }
        }
        self.volume = volume;
        self.gain = gain;
    }
}

impl Source {
    // Goes after the speaker smoothly, for word of them comes only so often.
    fn follow(&mut self, voice: &Voice) {
        let (place, speaker) = (voice.place, &voice.speaker);
        let step = less(speaker.mouth, self.mouth);
        if length(step) > JUMP {
            self.mouth = speaker.mouth;
        } else {
            self.mouth = along(self.mouth, step, GLIDE);
        }
        let facing = along(self.facing, less(speaker.facing, self.facing), GLIDE);
        self.facing = if length(facing) > 0.1 {
            unit(facing)
        } else {
            speaker.facing
        };
        for playing in &mut self.playing {
            if playing.leaving {
                continue;
            }
            match place.routes.iter().find(|route| route.key == playing.key) {
                Some(route) => playing.steer(route),
                None => playing.leaving = true,
            }
        }
        for route in &place.routes {
            let mut known = self.playing.iter();
            if !known.any(|playing| !playing.leaving && playing.key == route.key) {
                self.playing.push(Playing::new(route));
            }
        }
    }

    // All ways that have a direction.
    fn straight(
        &mut self,
        head: &Head,
        view: &View,
        voice: &Voice,
        layout: &Layout,
        mix: &mut [[f32; BLOCK]],
    ) {
        let speaker = Speaker {
            id: voice.speaker.id,
            mouth: self.mouth,
            facing: self.facing,
        };
        let mut again = Vec::new();
        for playing in &mut self.playing {
            let (way, far, facing) = playing
                .frozen
                .unwrap_or_else(|| playing.way.follow(&speaker, view.ear));
            let metres = far * UNIT;
            let late = metres / SPEED * RATE as f32 - voice.behind;
            // Too late already, if it is only ever heard late.
            let missed = voice.behind > 0.0 && late < 40.0;
            let late = late.max(40.0);
            if !playing.fresh
                && (late - 0.5 * (playing.delays[0] + playing.delays[1])).abs() > 300.0
            {
                // Somebody was moved. What was on its way still arrives.
                if !playing.leaving {
                    again.push(Playing {
                        fresh: true,
                        ..Playing::new(&Route {
                            key: playing.key,
                            way: playing.way,
                            gains: playing.gains,
                        })
                    });
                }
                playing.leaving = true;
                playing.frozen = playing.frozen.or(Some((way, far, facing)));
            }
            let stays = playing.leaving && playing.frozen.is_some();
            let goal = if playing.leaving || missed { 0.0 } else { 1.0 };
            // Six blocks from one to the other.
            let level = playing.level + (goal - playing.level).clamp(-0.17, 0.17);
            let loud = if voice.round {
                [1.0; BANDS]
            } else {
                mouth(facing)
            };
            let air = matter::air(metres);
            let near = NEAR / metres.max(NEAREST);
            let gains: Bands =
                std::array::from_fn(|i| playing.gains[i] * loud[i] * air[i] * near * level);
            let most = gains.iter().fold(0.0f32, |most, gain| most.max(*gain));
            let silent = most < 2e-5 && playing.level < 1e-3;
            playing.level = level;
            if silent {
                playing.delays = [late; 2];
                continue;
            }
            // Mirrors only colour a voice. What comes through walls or around
            // corners is another matter, and needs the finer filter.
            let fine = !matches!(playing.way, Way::Mirror { .. });
            match layout {
                Layout::Headphones => {
                    let turned = [
                        dot(way, view.forward),
                        dot(way, view.left),
                        dot(way, view.up),
                    ];
                    let ears = head.ears(turned);
                    let octaves = Octaves::new(&gains);
                    let colour = if fine {
                        None
                    } else {
                        Some(head.octaves(&gains))
                    };
                    for ear in 0..2 {
                        let mut shape = ears.shapes[ear];
                        if let Some(colour) = &colour {
                            shape.add(colour, 1.0);
                        }
                        // Close by, one ear is much nearer than the other.
                        let side = if ear == 0 { 1.0 } else { -1.0 } * RADIUS;
                        let apart = (metres * metres + side * side
                            - 2.0 * metres * side * turned[1])
                            .max(0.01)
                            .sqrt();
                        let nearer = (metres.max(0.2) / apart.max(0.1)).clamp(0.4, 2.5);
                        let taps = shape.taps().map(|tap| tap * nearer);
                        let goal = if stays {
                            playing.delays[ear]
                        } else {
                            late + ears.late[ear]
                        };
                        let from = if playing.fresh {
                            goal
                        } else {
                            playing.delays[ear]
                        };
                        let mut samples = [0.0; TAPS - 1 + BLOCK];
                        samples[..TAPS - 1].copy_from_slice(&playing.past[ear]);
                        let block = &mut samples[TAPS - 1..];
                        self.delay.read(from, goal, block);
                        if fine {
                            Octaves::run(
                                &playing.octaves,
                                &octaves,
                                &mut playing.states[ear],
                                block,
                            );
                        }
                        playing.past[ear].copy_from_slice(&samples[BLOCK..]);
                        playing.delays[ear] = goal;
                        let mut new = [0.0; BLOCK];
                        let mut old = [0.0; BLOCK];
                        convolve(&taps, &samples, &mut new);
                        convolve(&playing.taps[ear], &samples, &mut old);
                        playing.taps[ear] = taps;
                        for (i, x) in mix[ear].iter_mut().enumerate() {
                            *x += old[i] + (new[i] - old[i]) * part(i);
                        }
                    }
                    playing.octaves = octaves;
                }
                Layout::Speakers(speakers) => {
                    let octaves = Octaves::new(&gains);
                    let goal = if stays { playing.delays[0] } else { late };
                    let from = if playing.fresh {
                        goal
                    } else {
                        playing.delays[0]
                    };
                    let mut samples = [0.0; BLOCK];
                    self.delay.read(from, goal, &mut samples);
                    Octaves::run(
                        &playing.octaves,
                        &octaves,
                        &mut playing.states[0],
                        &mut samples,
                    );
                    playing.octaves = octaves;
                    playing.delays = [goal; 2];
                    let right = (-dot(way, view.left)).atan2(dot(way, view.forward));
                    let pans = pan(speakers, right);
                    playing.pans.resize(pans.len(), 0.0);
                    for (k, (&(channel, _), pan)) in speakers.iter().zip(&pans).enumerate() {
                        let old = playing.pans[k];
                        if let Some(out) = mix.get_mut(channel) {
                            for (i, (x, y)) in out.iter_mut().zip(&samples).enumerate() {
                                *x += y * (old + (pan - old) * part(i));
                            }
                        }
                    }
                    playing.pans = pans;
                }
            }
            playing.fresh = false;
        }
        self.playing
            .retain(|playing| !playing.leaving || playing.level > 0.0);
        self.playing.extend(again);
    }
}

// How strong something is on each speaker, by how far to the right it is.
fn pan(speakers: &[(usize, f32)], right: f32) -> Vec<f32> {
    let mut pans = vec![0.0; speakers.len()];
    if let [_, _] = speakers {
        // Two speakers have no behind, so it is folded to the front.
        let side = (right.sin() / speakers[1].1.sin()).clamp(-1.0, 1.0);
        let (b, a) = ((side + 1.0) * FRAC_PI_4).sin_cos();
        return vec![a, b];
    }
    for i in 0..speakers.len() {
        let next = (i + 1) % speakers.len();
        let wide = (speakers[next].1 - speakers[i].1).rem_euclid(2.0 * PI);
        let off = (right - speakers[i].1).rem_euclid(2.0 * PI);
        if off <= wide {
            let (b, a) = (off / wide.max(0.01) * 2.0 * FRAC_PI_4).sin_cos();
            pans[i] = a;
            pans[next] = b;
            break;
        }
    }
    pans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::dsp::rms;

    const VIEW: View = View {
        ear: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        left: [0.0, 1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };

    fn open() -> Place {
        Place {
            routes: vec![Route {
                key: 0,
                way: Way::Straight,
                gains: [1.0; BANDS],
            }],
            ring: None,
        }
    }

    fn tone(block: usize, frequency: f32) -> Vec<f32> {
        (0..BLOCK)
            .map(|i| {
                let at = (block * BLOCK + i) as f32 / RATE as f32;
                0.2 * (2.0 * PI * frequency * at).sin()
            })
            .collect()
    }

    fn play(mouth: impl Fn(usize) -> Vec3, layout: &Layout, channels: usize) -> Vec<Vec<f32>> {
        let mut mixer = Mixer::new();
        let place = open();
        let mut all = vec![Vec::new(); channels];
        for block in 0..60 {
            let dry = tone(block, 500.0);
            let voice = Voice {
                speaker: Speaker {
                    id: 1,
                    mouth: mouth(block),
                    facing: [-1.0, 0.0, 0.0],
                },
                place: &place,
                dry: &dry,
                round: true,
                behind: 0.0,
            };
            let mut out = vec![0.0; BLOCK * channels];
            mixer.render(&VIEW, &[voice], layout, 1.0, channels, &mut out);
            if block >= 30 {
                for (i, x) in out.iter().enumerate() {
                    all[i % channels].push(*x);
                }
            }
        }
        all
    }

    #[test]
    fn a_voice_is_as_loud_as_it_is_far() {
        let level = |metres: f32| {
            let out = play(|_| [metres / UNIT, 0.0, 0.0], &Layout::Headphones, 2);
            (rms(&out[0]) + rms(&out[1])) / 2.0
        };
        let (near, far) = (level(2.0), level(20.0));
        assert!((near / 0.1414 - 1.0).abs() < 0.3, "{near}");
        assert!((near / far - 10.0).abs() < 0.4, "{}", near / far);
        let left = play(|_| [0.0, 3.0 / UNIT, 0.0], &Layout::Headphones, 2);
        assert!(rms(&left[0]) > 1.4 * rms(&left[1]));
        let left = play(|_| [0.0, 0.3 / UNIT, 0.0], &Layout::Headphones, 2);
        assert!(rms(&left[0]) > 2.0 * rms(&left[1]));
    }

    #[test]
    fn nothing_clicks_while_somebody_walks_or_is_moved() {
        // The steepest step of a tone, next to which a click would stick out.
        let steepest = |samples: &[f32]| {
            samples
                .windows(3)
                .fold(0.0f32, |most, w| most.max((w[2] - 2.0 * w[1] + w[0]).abs()))
        };
        let still = play(|_| [80.0, 0.0, 0.0], &Layout::Headphones, 2);
        let walks = play(
            |i| [80.0, i as f32 * 2.0 - 60.0, 0.0],
            &Layout::Headphones,
            2,
        );
        assert!(steepest(&walks[0]) < 1.6 * steepest(&still[0]));
        let moved = |i: usize| {
            if i < 45 {
                [80.0, 0.0, 0.0]
            } else {
                [80.0, 900.0, 0.0]
            }
        };
        let moved = play(moved, &Layout::Headphones, 2);
        assert!(steepest(&moved[0]) < 1.6 * steepest(&still[0]));
    }

    #[test]
    fn speakers_take_what_is_on_their_side() {
        let two = Layout::Speakers(vec![(0, -0.52), (1, 0.52)]);
        let out = play(|_| [0.0, 100.0, 0.0], &two, 2);
        assert!(rms(&out[0]) > 20.0 * rms(&out[1]));
        let front = play(|_| [100.0, 0.0, 0.0], &two, 2);
        assert!((rms(&front[0]) / rms(&front[1]) - 1.0).abs() < 0.02);
        let four = [(2, -2.36), (0, -0.79), (1, 0.79), (3, 2.36)];
        let out = play(
            |_| [-100.0, -100.0, 0.0],
            &Layout::Speakers(four.to_vec()),
            4,
        );
        assert!(rms(&out[3]) > 20.0 * rms(&out[0]));
    }

    #[test]
    fn nothing_is_too_loud() {
        let out = play(|_| [3.0, 0.0, 0.0], &Layout::Headphones, 2);
        assert!(out.iter().flatten().all(|x| x.abs() <= 1.0));
        assert!(rms(&out[0]) > 0.3);
    }
}
