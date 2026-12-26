use super::dsp::{Biquad, RATE, Random};
use super::hulls::Vec3;
use super::tail::BLOCK;
use std::f32::consts::PI;

static CHIRP: &[u8] = include_bytes!("../../../assets/voice/chirp.raw");
pub(crate) const LEAD: usize = 8640;
const SWING: f32 = 2500.0;
const WAVE: f32 = 0.672;
const BURST: f32 = 0.08;
pub(crate) const WORST: f32 = 9.5;

fn chirp(at: usize) -> f32 {
    match CHIRP.get(2 * at..2 * at + 2) {
        Some(bytes) => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32_768.0,
        None => 0.0,
    }
}

#[derive(Clone)]
pub(crate) struct Carrier {
    pub re: [f32; BLOCK],
    pub im: [f32; BLOCK],
}

pub(crate) struct Sender {
    waiting: Vec<f32>,
    at: usize,
    down: Option<usize>,
    up: Option<usize>,
    microphone: [Biquad; 4],
    loudness: f32,
    before: f32,
    splatter: [Biquad; 2],
    turn: f32,
    drift: f32,
}

impl Sender {
    pub fn new(seed: u32) -> Self {
        let drift = (Random::new(u64::from(seed) + 17).even()) * 280.0;
        Self {
            waiting: vec![0.0; LEAD],
            at: 0,
            down: None,
            up: None,
            microphone: [
                Biquad::high_pass(280.0, 0.7),
                Biquad::high_pass(280.0, 0.7),
                Biquad::peak(2200.0, 1.2, 5.0),
                Biquad::low_pass(5000.0, 0.7),
            ],
            loudness: 0.0,
            before: 0.0,
            splatter: [
                Biquad::low_pass(3000.0, 0.54),
                Biquad::low_pass(3000.0, 1.31),
            ],
            turn: 0.0,
            drift,
        }
    }

    pub fn sending(&self) -> bool {
        self.down.is_some()
    }

    pub fn send(&mut self, voice: &[f32], pressed: bool) -> Option<Carrier> {
        if pressed {
            self.down = self.down.or(Some(0));
            self.up = None;
        } else if self.down.is_some() {
            self.up = self.up.or(Some(0));
        }
        let down = self.down?;
        let mut carrier = Carrier {
            re: [0.0; BLOCK],
            im: [0.0; BLOCK],
        };
        for i in 0..BLOCK {
            let mut x = if pressed {
                voice.get(i).copied().unwrap_or(0.0)
            } else {
                0.0
            };
            for filter in &mut self.microphone {
                x = filter.next(x);
            }
            let level = x.abs();
            let speed = if level > self.loudness {
                0.004
            } else {
                0.000_12
            };
            self.loudness += (level - self.loudness) * speed;
            x *= 0.42 / self.loudness.max(0.006);
            let x = std::mem::replace(&mut self.waiting[self.at], x);
            self.at = (self.at + 1) % LEAD;
            let ends = self
                .up
                .map(|up| (up + i).wrapping_sub(LEAD))
                .filter(|at| *at < LEAD);
            let data = ends.or(Some(down + i).filter(|at| *at < LEAD));
            let x = match data {
                Some(at) => 0.17 * chirp(at),
                None => {
                    let raised = (x - 0.962 * self.before) * 4.2;
                    self.before = x;
                    raised.clamp(-1.0, 1.0)
                }
            };
            let x = self.splatter.iter_mut().fold(x, |x, filter| filter.next(x));
            self.turn += 2.0 * PI * (SWING * x + self.drift) / RATE as f32;
            if self.turn.abs() > PI {
                self.turn -= 2.0 * PI * self.turn.signum();
            }
            (carrier.im[i], carrier.re[i]) = self.turn.sin_cos();
        }
        self.down = Some(down + BLOCK);
        if let Some(up) = &mut self.up {
            *up += BLOCK;
            if *up >= 2 * LEAD {
                (self.down, self.up) = (None, None);
                self.waiting.fill(0.0);
            }
        }
        for filter in self.microphone.iter_mut().chain(&mut self.splatter) {
            filter.settle();
        }
        Some(carrier)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Link {
    pub re: f32,
    pub im: f32,
}

pub(crate) const FREE: f32 = 60.0;

impl Link {
    pub fn new(pair: u32, strength: f32, open: f32, most: f32, from: Vec3, to: Vec3) -> Self {
        let mut random = Random::new(u64::from(pair) + 446);
        let straight = 0.35 + 0.6 * open.clamp(0.0, 1.0);
        let (mut re, mut im) = (straight.sqrt(), 0.0);
        let share = ((1.0 - straight) / 8.0).sqrt();
        for _ in 0..8 {
            let [a, b] = [0, 1].map(|_| random.even() * PI);
            let (c, d) = (random.even() * 0.4, random.part() * 2.0 * PI);
            let way = to[0] * a.cos() + to[1] * a.sin() + to[2] * c;
            let back = from[0] * b.cos() + from[1] * b.sin() - from[2] * c;
            let (sin, cos) = (2.0 * PI * (way + back) / WAVE + d).sin_cos();
            re += share * cos;
            im += share * sin;
        }
        let size = (re * re + im * im).sqrt().max(1e-3);
        let gain = 10f32.powf(strength / 20.0);
        let gain = gain.max(10f32.powf(WORST / 20.0) / size);
        let gain = gain.min(10f32.powf(most / 20.0) / size);
        Self {
            re: re * gain,
            im: im * gain,
        }
    }
}

pub(crate) struct Receiver {
    random: Random,
    links: Vec<(u32, Link)>,
    filter: [[Biquad; 3]; 2],
    last: [f32; 2],
    hiss: [Biquad; 2],
    noise: f32,
    hold: usize,
    open: f32,
    low: f32,
    sound: [Biquad; 5],
    speaker: Speaker,
}

impl Receiver {
    pub fn new(seed: u32) -> Self {
        let narrow = [
            Biquad::low_pass(6000.0, 0.518),
            Biquad::low_pass(6000.0, 0.707),
            Biquad::low_pass(6000.0, 1.932),
        ];
        Self {
            random: Random::new(u64::from(seed) + 1931),
            links: Vec::new(),
            filter: [narrow; 2],
            last: [0.0; 2],
            hiss: [Biquad::high_pass(6500.0, 0.7); 2],
            noise: 1.0,
            hold: 0,
            open: 0.0,
            low: 0.0,
            sound: [
                Biquad::high_pass(320.0, 0.54),
                Biquad::high_pass(320.0, 1.31),
                Biquad::low_pass(3100.0, 0.54),
                Biquad::low_pass(3100.0, 1.31),
                Biquad::peak(1600.0, 0.8, 2.0),
            ],
            speaker: Speaker::new(),
        }
    }

    pub fn receive(
        &mut self,
        carriers: &[(u32, &Carrier, Link)],
        muted: bool,
        out: &mut [f32; BLOCK],
    ) {
        out.fill(0.0);
        if carriers.is_empty() && self.hold == 0 && self.open < 1e-4 {
            self.noise = 1.0;
            self.speaker.rest();
            return;
        }
        if carriers.is_empty() {
            self.open = self.open.min(BURST);
        }
        let rough = carriers
            .iter()
            .map(|(_, _, link)| link.re.hypot(link.im) / 10f32.powf(WORST / 20.0))
            .reduce(f32::max)
            .filter(|best| *best < 0.99);
        let mut re = [0.0; BLOCK];
        let mut im = [0.0; BLOCK];
        for (id, carrier, link) in carriers {
            let last = self.links.iter().find(|known| known.0 == *id);
            let from = last.map_or(*link, |known| known.1);
            for i in 0..BLOCK {
                let part = i as f32 / BLOCK as f32;
                let a = from.re + (link.re - from.re) * part;
                let b = from.im + (link.im - from.im) * part;
                re[i] += carrier.re[i] * a - carrier.im[i] * b;
                im[i] += carrier.re[i] * b + carrier.im[i] * a;
            }
        }
        self.links = carriers.iter().map(|(id, _, link)| (*id, *link)).collect();
        for i in 0..BLOCK {
            let [a, b] = self.random.normal();
            let mut now = [re[i] + 1.41 * a, im[i] + 1.41 * b];
            for (x, filters) in now.iter_mut().zip(&mut self.filter) {
                *x = filters.iter_mut().fold(*x, |x, filter| filter.next(x));
            }
            let [x, y] = now;
            let [last_x, last_y] = self.last;
            self.last = now;
            let turned = (y * last_x - x * last_y).atan2(x * last_x + y * last_y + 1e-20);
            let heard = (turned * RATE as f32 / (2.0 * PI * SWING)).clamp(-2.4, 2.4);
            let hiss = self.hiss.iter_mut().fold(heard, |x, filter| filter.next(x));
            self.noise += (hiss.abs() - self.noise) * 0.002;
            if rough.is_some() || self.noise < 0.42 {
                self.hold = RATE * 17 / 100;
            } else {
                self.hold = self.hold.saturating_sub(1);
            }
            let goal = match (self.hold, carriers.is_empty()) {
                (0, _) => 0.0,
                (_, true) => BURST,
                (_, false) => rough.unwrap_or(1.0),
            };
            self.open += (goal - self.open) * 0.02;
            self.low += (heard - self.low) * 0.038;
            let x = self
                .sound
                .iter_mut()
                .fold(self.low * 2.6, |x, filter| filter.next(x));
            out[i] = if muted { 0.0 } else { x * self.open };
        }
        for filter in self.filter.iter_mut().flatten().chain(&mut self.sound) {
            filter.settle();
        }
        self.speaker.play(out);
    }
}

pub(crate) struct Speaker {
    filters: [Biquad; 5],
}

impl Speaker {
    pub fn new() -> Self {
        Self {
            filters: [
                Biquad::high_pass(480.0, 1.1),
                Biquad::peak(950.0, 2.2, 6.0),
                Biquad::peak(2300.0, 3.0, 5.0),
                Biquad::peak(1500.0, 4.0, -4.0),
                Biquad::low_pass(4200.0, 0.8),
            ],
        }
    }

    fn rest(&mut self) {
        for filter in &mut self.filters {
            filter.settle();
        }
    }

    pub fn play(&mut self, samples: &mut [f32]) {
        for x in samples.iter_mut() {
            let pushed = *x * 1.7 + 0.06;
            let driven = pushed.tanh() - 0.06f32.tanh();
            *x = self
                .filters
                .iter_mut()
                .fold(driven, |x, filter| filter.next(x))
                * 0.4;
        }
        self.rest();
    }
}

pub(crate) struct Button {
    pressed: bool,
    at: usize,
    speaker: Speaker,
}

impl Button {
    pub fn new() -> Self {
        Self {
            pressed: false,
            at: usize::MAX,
            speaker: Speaker::new(),
        }
    }

    pub fn play(&mut self, pressed: bool, out: &mut [f32; BLOCK]) {
        if pressed != self.pressed {
            self.pressed = pressed;
            self.at = 0;
        }
        out.fill(0.0);
        if self.at < LEAD + RATE / 20 {
            for x in out.iter_mut() {
                *x = 0.45 * chirp(self.at);
                self.at += 1;
            }
            self.speaker.play(out);
            for x in out.iter_mut() {
                *x *= 0.32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::dsp::{Fourier, Spectrum, rms};

    fn talk(
        strength: f32,
        blocks: usize,
        pressed: usize,
        voice: impl Fn(usize) -> f32,
    ) -> Vec<f32> {
        let (mut sender, mut receiver) = (Sender::new(1), Receiver::new(2));
        let mut all = Vec::new();
        let gain = 10f32.powf(strength / 20.0);
        for block in 0..blocks {
            let samples: Vec<f32> = (0..BLOCK).map(|i| voice(block * BLOCK + i)).collect();
            let carrier = sender.send(&samples, block < pressed);
            let carriers: Vec<_> = carrier
                .iter()
                .map(|carrier| (1, carrier, Link { re: gain, im: 0.0 }))
                .collect();
            let mut out = [0.0; BLOCK];
            receiver.receive(&carriers, false, &mut out);
            all.extend(out);
        }
        all
    }

    fn tone(i: usize) -> f32 {
        0.15 * (2.0 * PI * 1000.0 * i as f32 / RATE as f32).sin()
    }

    fn purity(samples: &[f32]) -> f32 {
        let mut fourier = Fourier::new(16_384);
        let mut spectrum = Spectrum::new(fourier.bins());
        let shaped: Vec<f32> = samples[..16_384]
            .iter()
            .enumerate()
            .map(|(i, x)| x * (0.5 - 0.5 * (2.0 * PI * i as f32 / 16_384.0).cos()))
            .collect();
        fourier.forward(&shaped, &mut spectrum);
        let (mut tone, mut rest) = (0.0, 0.0);
        for i in 0..fourier.bins() {
            let power = spectrum.re[i].powi(2) + spectrum.im[i].powi(2);
            let frequency = (i * RATE) as f32 / 16_384.0;
            let off = (frequency / 1000.0 - (frequency / 1000.0).round()).abs() * 1000.0;
            if off < 15.0 {
                tone += power
            } else {
                rest += power
            }
        }
        10.0 * (tone / rest).log10()
    }

    #[test]
    fn a_good_link_is_clear_and_a_bad_one_hisses() {
        let good = purity(&talk(35.0, 100, 100, tone)[20_000..]);
        let fair = purity(&talk(16.0, 100, 100, tone)[20_000..]);
        let bad = purity(&talk(8.0, 100, 100, tone)[20_000..]);
        assert!(
            good > 25.0 && good - fair > 8.0 && fair - bad > 5.0,
            "{good} {fair} {bad}"
        );
        assert!(bad > 0.0, "{bad}");
    }

    #[test]
    fn it_chirps_speaks_chirps_and_ends_in_static() {
        let blocks = 200;
        let heard = talk(35.0, blocks, 60, tone);
        let at = |ms: usize| ms * RATE / 1000;
        let level = |from: usize, to: usize| rms(&heard[at(from)..at(to)]);
        let voice = level(250, 780);
        assert!(voice > 0.1, "{voice}");
        let quieter = |level: f32| (0.05..0.6).contains(&(level / voice));
        assert!(quieter(level(20, 170)), "{}", level(20, 170));
        assert!(purity(&heard[at(250)..]) > 25.0);
        let ends = 60 * BLOCK * 1000 / RATE;
        assert!(quieter(level(ends + 190, ends + 350)));
        let burst = level(ends + 385, ends + 480);
        assert!(quieter(burst), "{burst}");
        assert!(level(ends + 800, ends + 1000) < 1e-5);
        assert!(talk(35.0, 20, 0, tone).iter().all(|x| *x == 0.0));
    }

    #[test]
    fn the_stronger_of_two_wins() {
        let (mut one, mut two) = (Sender::new(1), Sender::new(2));
        let mut receiver = Receiver::new(3);
        let mut all = Vec::new();
        for block in 0..80 {
            let voice: Vec<f32> = (0..BLOCK).map(|i| tone(block * BLOCK + i)).collect();
            let (a, b) = (
                one.send(&voice, true).unwrap(),
                two.send(&[], true).unwrap(),
            );
            let link = |db: f32| Link {
                re: 10f32.powf(db / 20.0),
                im: 0.0,
            };
            let mut out = [0.0; BLOCK];
            receiver.receive(&[(1, &a, link(38.0)), (2, &b, link(20.0))], false, &mut out);
            all.extend(out);
        }
        assert!(purity(&all[20_000..]) > 6.0, "{}", purity(&all[20_000..]));
    }

    #[test]
    fn a_link_fades_from_step_to_step() {
        let walk = |strength: f32, open: f32| {
            let all = (0..400).map(|i| {
                let place = [i as f32 * 0.05, 2.0, 1.0];
                let link = Link::new(3, strength, open, FREE, [0.0; 3], place);
                10.0 * (link.re * link.re + link.im * link.im).log10()
            });
            let (sum, low, high) = all.fold((0.0, f32::INFINITY, f32::NEG_INFINITY), |sum, x| {
                (sum.0 + x, x.min(sum.1), x.max(sum.2))
            });
            (sum / 400.0, low, high)
        };
        let (mean, low, _) = walk(38.0, 0.0);
        assert!(
            (mean - 38.0).abs() < 4.0 && mean - low > 8.0,
            "{mean} {low}"
        );
        let (mean, low, _) = walk(38.0, 1.0);
        assert!(mean - low < 8.0, "{mean} {low}");
        let (_, low, high) = walk(WORST, 0.0);
        assert!(low > WORST - 0.01 && high > WORST + 2.0, "{low} {high}");
    }
}
