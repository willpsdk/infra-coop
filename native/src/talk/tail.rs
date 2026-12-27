//! Lets a voice ring in the echo of a room. The echo is spun out of noise that
//! is as strong at each moment, in each octave and from each direction as the
//! rays found, and every sample of the voice then sets all of it off again.

use super::dsp::{BANDS, Bands, CENTRES, Fourier, RATE, Random, SPEED, Spectrum};
use super::matter;
use super::rooms::{Echo, HOP};
use std::sync::Arc;

pub(crate) const BLOCK: usize = 512;
const LARGE: usize = 4096;
// The first echoes are worked out in small steps, the later ones in large ones.
const EARLY: usize = 16;
const START: usize = EARLY * BLOCK;
const NOISE: usize = 1 << 17;
// From everywhere, from the north and from the west, as the map has it.
pub(crate) const SIDES: usize = 3;
type Sides = [Spectrum; SIDES];

/// An echo ready to be played.
pub(crate) struct Ring {
    early: Vec<Sides>,
    late: Vec<Sides>,
}

/// Makes rings of echoes.
pub(crate) struct Spinner {
    noise: Vec<Vec<f32>>,
    small: Fourier,
    large: Fourier,
}

fn sides(bins: usize) -> Sides {
    std::array::from_fn(|_| Spectrum::new(bins))
}

impl Spinner {
    pub fn new() -> Self {
        let mut fourier = Fourier::new(NOISE);
        let mut random = Random::new(251_110);
        let mut white = vec![0.0; NOISE];
        for pair in white.as_chunks_mut::<2>().0 {
            pair.copy_from_slice(&random.normal());
        }
        let mut whole = Spectrum::new(fourier.bins());
        fourier.forward(&white, &mut whole);
        let noise = (0..BANDS).map(|band| {
            let mut part = whole.clone();
            for i in 0..part.re.len() {
                let frequency = (i * RATE) as f32 / NOISE as f32;
                let at = (frequency.max(1.0) / CENTRES[0])
                    .log2()
                    .clamp(0.0, BANDS as f32 - 1.0);
                let off = (at - band as f32).abs();
                // The octaves add up to all of the noise again.
                let mut share = if off < 1.0 {
                    0.5 + 0.5 * (off * std::f32::consts::PI).cos()
                } else {
                    0.0
                };
                share *= (frequency / 40.0).min(1.0);
                part.re[i] *= share;
                part.im[i] *= share;
            }
            let mut samples = vec![0.0; NOISE];
            fourier.inverse(&part, &mut samples);
            samples
        });
        Self {
            noise: noise.collect(),
            small: Fourier::new(2 * BLOCK),
            large: Fourier::new(2 * LARGE),
        }
    }

    // `seed` keeps the echoes of different voices apart, and `sooner` is how
    // many samples of the echo have gone by before it can be played.
    pub fn spin(&mut self, echo: &Echo, seed: u32, sooner: usize) -> Ring {
        let mut samples = self.samples(echo, seed);
        for side in &mut samples {
            side.drain(..sooner.min(side.len()));
        }
        let length = samples[0].len();
        let cut = |fourier: &mut Fourier, from: usize, size: usize| {
            let mut out = sides(fourier.bins());
            for (side, out) in samples.iter().zip(&mut out) {
                let mut part = vec![0.0; 2 * size];
                let to = (from + size).min(length);
                part[..to - from].copy_from_slice(&side[from..to]);
                fourier.forward(&part, out);
            }
            out
        };
        let early = (0..length.min(START)).step_by(BLOCK);
        let early = early
            .map(|from| cut(&mut self.small, from, BLOCK))
            .collect();
        let late = (START..length.max(START)).step_by(LARGE);
        let late = late.map(|from| cut(&mut self.large, from, LARGE)).collect();
        Ring { early, late }
    }

    fn samples(&self, echo: &Echo, seed: u32) -> [Vec<f32>; SIDES] {
        let steps = echo.energy.len();
        let mut out: [Vec<f32>; SIDES] = std::array::from_fn(|_| vec![0.0; steps * HOP]);
        // Pressure in each octave: of what comes from one direction for each of
        // the three sides, and of what comes from everywhere.
        let parts: Vec<[Bands; SIDES + 1]> = (0..steps)
            .map(|i| {
                let far = i as f32 * HOP as f32 / RATE as f32 * SPEED;
                let air = matter::air(far);
                let from = echo.from[i];
                let sharp = super::trace::length(from).min(1.0);
                let way = super::trace::unit(from);
                let level: Bands = std::array::from_fn(|band| {
                    air[band] * (echo.energy[i][band] / HOP as f32).max(0.0).sqrt()
                });
                let one = level.map(|x| x * sharp.sqrt());
                let all = level.map(|x| x * (1.0 - sharp).sqrt());
                [one, one.map(|x| x * way[0]), one.map(|x| x * way[1]), all]
            })
            .collect();
        let start = seed as usize * 7919;
        for band in 0..BANDS {
            let noise = &self.noise[band];
            // The same noise far away from itself is as good as another one.
            let place = |k: usize, i: usize| (start + k * (NOISE / 4) + i) & (NOISE - 1);
            for i in 0..steps {
                let next = &parts[(i + 1).min(steps - 1)];
                let now = &parts[i];
                if (0..=SIDES).all(|k| now[k][band] == 0.0 && next[k][band] == 0.0) {
                    continue;
                }
                let fade = |k: usize, j: usize| {
                    let part = j as f32 / HOP as f32;
                    now[k][band] + (next[k][band] - now[k][band]) * part
                };
                for (side, out) in out.iter_mut().enumerate() {
                    // A third of the energy from everywhere is along each axis.
                    let share = if side == 0 { 1.0 } else { 0.577_35 };
                    for (j, x) in out[i * HOP..][..HOP].iter_mut().enumerate() {
                        let at = i * HOP + j;
                        *x += fade(side, j) * noise[place(0, at)]
                            + share * fade(SIDES, j) * noise[place(side + 1, at)];
                    }
                }
            }
        }
        out
    }
}

/// Plays a voice in rings, one after the other as the room around it changes.
pub(crate) struct Tail {
    small: Fourier,
    large: Fourier,
    // The voice so far, newest first at `now`.
    early: Vec<Spectrum>,
    late: Vec<Spectrum>,
    now: [usize; 2],
    // The last samples, for the transforms of both sizes.
    past: Vec<f32>,
    filled: usize,
    rings: [Option<Arc<Ring>>; 2],
    // How many blocks of the change to the second ring are left.
    change: usize,
    // The rings that the late echo is being made with, the old and the new one.
    slow: [Option<Arc<Ring>>; 2],
    sums: [Sides; 2],
    ready: [Vec<f32>; SIDES],
    quiet: usize,
    work: Vec<f32>,
    spare: Sides,
}

const CHANGE: usize = 4;
const LATE: usize = 48;

impl Tail {
    pub fn new() -> Self {
        let (small, large) = (Fourier::new(2 * BLOCK), Fourier::new(2 * LARGE));
        let (few, many) = (small.bins(), large.bins());
        Self {
            early: vec![Spectrum::new(few); EARLY],
            late: vec![Spectrum::new(many); LATE],
            now: [0; 2],
            past: vec![0.0; 2 * LARGE],
            filled: 0,
            rings: [None, None],
            change: 0,
            slow: [None, None],
            sums: [sides(many), sides(many)],
            ready: std::array::from_fn(|_| vec![0.0; LARGE]),
            quiet: usize::MAX / 2,
            work: vec![0.0; 2 * LARGE],
            spare: sides(few),
            small,
            large,
        }
    }

    pub fn change(&mut self, ring: Arc<Ring>) {
        if self.change == 0 {
            if self.rings[0].is_none() {
                self.rings[0] = Some(ring);
            } else {
                self.rings[1] = Some(ring);
                self.change = CHANGE;
            }
        }
    }

    // Whether a ring given now would be taken.
    pub fn settled(&self) -> bool {
        self.change == 0
    }

    // Adds what one block of a voice and all before it make in the room.
    pub fn run(&mut self, voice: &[f32], out: &mut [Vec<f32>; SIDES]) {
        let silent = voice.iter().all(|x| x.abs() < 1e-7);
        self.quiet = if silent {
            self.quiet.saturating_add(1)
        } else {
            0
        };
        if self.quiet > (LATE + 4) * LARGE / BLOCK {
            // Nothing rings any more.
            if self.change > 0 {
                self.change = 0;
                self.rings[0] = self.rings[1].take();
            }
            return;
        }
        // The window of the large transform moves on by one block.
        let end = LARGE + self.filled;
        self.past[end..end + BLOCK].copy_from_slice(&voice[..BLOCK]);
        self.now[0] = (self.now[0] + EARLY - 1) % EARLY;
        let mut last = [0.0; 2 * BLOCK];
        last.copy_from_slice(&self.past[end - BLOCK..end + BLOCK]);
        self.small.forward(&last, &mut self.early[self.now[0]]);
        self.play(out);
        let step = self.filled / BLOCK;
        self.gather(step);
        for (ready, out) in self.ready.iter().zip(out.iter_mut()) {
            let part = &ready[self.filled..self.filled + BLOCK];
            for (x, y) in out.iter_mut().zip(part) {
                *x += y;
            }
        }
        self.filled += BLOCK;
        if self.filled == LARGE {
            self.filled = 0;
            self.turn();
        }
    }

    fn play(&mut self, out: &mut [Vec<f32>; SIDES]) {
        for which in 0..2 {
            let Some(ring) = &self.rings[which] else {
                continue;
            };
            for spectrum in &mut self.spare {
                spectrum.clear();
            }
            for (i, part) in ring.early.iter().enumerate() {
                let voice = &self.early[(self.now[0] + i) % EARLY];
                for (sum, part) in self.spare.iter_mut().zip(part) {
                    sum.add_product(voice, part);
                }
            }
            // One ring fades out while the other one fades in.
            let share = |at: usize| {
                let done = (CHANGE - self.change) * BLOCK + at;
                let part = done as f32 / (CHANGE * BLOCK) as f32;
                match (self.change, which) {
                    (0, 0) => 1.0,
                    (_, 0) => 1.0 - part,
                    _ => part,
                }
            };
            for (sum, out) in self.spare.iter().zip(out.iter_mut()) {
                let work = &mut self.work[..2 * BLOCK];
                self.small.inverse(sum, work);
                for (i, (x, y)) in out.iter_mut().zip(&work[BLOCK..]).enumerate() {
                    *x += y * share(i);
                }
            }
        }
        if self.change > 0 {
            self.change -= 1;
            if self.change == 0 {
                self.rings[0] = self.rings[1].take();
            }
        }
    }

    // One of eight equal parts of the late echo, so that no block takes longer
    // than another.
    fn gather(&mut self, step: usize) {
        const STEPS: usize = LARGE / BLOCK;
        for (ring, sums) in self.slow.iter().zip(&mut self.sums) {
            let Some(ring) = ring else {
                continue;
            };
            let count = ring.late.len().min(LATE);
            for i in count * step / STEPS..count * (step + 1) / STEPS {
                let voice = &self.late[(self.now[1] + i) % LATE];
                for (sum, part) in sums.iter_mut().zip(&ring.late[i]) {
                    sum.add_product(voice, part);
                }
            }
        }
    }

    // Every so many blocks: what was gathered is played next.
    fn turn(&mut self) {
        let both = self.slow[1].is_some();
        for (side, ready) in self.ready.iter_mut().enumerate() {
            self.large.inverse(&self.sums[0][side], &mut self.work);
            ready.copy_from_slice(&self.work[LARGE..]);
            if both {
                self.large.inverse(&self.sums[1][side], &mut self.work);
                for (i, (x, y)) in ready.iter_mut().zip(&self.work[LARGE..]).enumerate() {
                    *x += (y - *x) * i as f32 / LARGE as f32;
                }
            }
        }
        for sum in self.sums.iter_mut().flatten() {
            sum.clear();
        }
        self.now[1] = (self.now[1] + LATE - 1) % LATE;
        self.large.forward(&self.past, &mut self.late[self.now[1]]);
        self.past.copy_within(LARGE.., 0);
        if let Some(new) = self.slow[1].take() {
            self.slow[0] = Some(new);
        }
        let newest = self.rings[1].as_ref().or(self.rings[0].as_ref()).cloned();
        match (&self.slow[0], &newest) {
            (Some(old), Some(new)) if !Arc::ptr_eq(old, new) => self.slow[1] = newest,
            (None, _) => self.slow[0] = newest,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::dsp::rms;

    // An echo that dies away over so many steps, half as strong at the top.
    fn echo(steps: usize, from: [f32; 3]) -> Echo {
        let level = |i: usize| 0.02 * (-(i as f32) / steps as f32 * 9.0).exp();
        Echo {
            energy: (0..steps)
                .map(|i| {
                    std::array::from_fn(|band| {
                        if i < 5 {
                            0.0
                        } else if band > 5 {
                            0.25 * level(i)
                        } else {
                            level(i)
                        }
                    })
                })
                .collect(),
            from: vec![from; steps],
        }
    }

    #[test]
    fn a_ring_is_as_strong_as_the_echo() {
        let echo = echo(200, [0.0; 3]);
        let samples = Spinner::new().samples(&echo, 1);
        let wanted: f32 = echo.energy.iter().map(|step| step[4]).sum();
        let mut fourier = Fourier::new(1 << 16);
        let mut spectrum = Spectrum::new(fourier.bins());
        for (side, share) in [(0, 1.0), (1, 1.0 / 3.0), (2, 1.0 / 3.0)] {
            let mut part = samples[side].clone();
            part.resize(1 << 16, 0.0);
            fourier.forward(&part, &mut spectrum);
            // Around 1000 Hz, what comes back of a steady sound.
            let bins = 1000 * (1 << 16) / RATE..1400 * (1 << 16) / RATE;
            let count = bins.len() as f32;
            let sum: f32 = bins
                .map(|i| spectrum.re[i].powi(2) + spectrum.im[i].powi(2))
                .sum();
            let got = sum / count / share;
            assert!(
                (0.7..1.4).contains(&(got / wanted)),
                "{side}: {got} {wanted}"
            );
        }
        // From one side only, all three are the same noise.
        let samples = Spinner::new().samples(&self::echo(100, [0.0, 1.0, 0.0]), 1);
        assert!(samples[1].iter().all(|x| x.abs() < 1e-6));
        assert!(
            samples[0]
                .iter()
                .zip(&samples[2])
                .all(|(a, b)| (a - b).abs() < 1e-5)
        );
    }

    #[test]
    fn a_tail_is_the_whole_convolution() {
        let echo = echo(120, [0.0; 3]);
        let mut spinner = Spinner::new();
        let answer = spinner.samples(&echo, 2);
        assert!(answer[0].len() > START + 2 * LARGE);
        let ring = Arc::new(spinner.spin(&echo, 2, 0));
        let mut tail = Tail::new();
        tail.change(ring.clone());
        // Two clicks, of which the second one is not at the start of a block.
        let clicks = [(0, 1.0), (7000, -0.5)];
        let mut out = [Vec::new(), Vec::new(), Vec::new()];
        for block in 0..70 {
            let mut voice = [0.0; BLOCK];
            for (at, loud) in clicks {
                if at / BLOCK == block {
                    voice[at % BLOCK] = loud;
                }
            }
            let mut now: [Vec<f32>; SIDES] = std::array::from_fn(|_| vec![0.0; BLOCK]);
            // The same ring again must not be heard.
            if block == 20 {
                tail.change(Arc::new(spinner.spin(&echo, 2, 0)));
            }
            tail.run(&voice, &mut now);
            for (out, now) in out.iter_mut().zip(now) {
                out.extend(now);
            }
        }
        for (out, answer) in out.iter().zip(&answer) {
            for (i, x) in out.iter().enumerate() {
                let get = |k: usize| answer.get(k).copied().unwrap_or(0.0);
                let wanted = get(i) - 0.5 * if i < 7000 { 0.0 } else { get(i - 7000) };
                assert!((x - wanted).abs() < 2e-5, "{i}: {x} {wanted}");
            }
        }
        assert!(rms(&out[0][..4096]) > 1e-3);
    }
}
