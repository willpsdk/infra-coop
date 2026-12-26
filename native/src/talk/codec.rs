//! Packs a voice for the way through the game's own connection. Each packet
//! stands on its own, so a lost one costs no more than its own moment.
//!
//! A frame is turned into its frequencies. How loud each group of them is goes
//! first, then the frequencies themselves, in steps as coarse as that loudness
//! hides. Both are written by a range coder that learns as it goes.

use super::dsp::{Complex, Random};
use std::f32::consts::PI;

// Samples in a frame, 10.7 ms.
pub(crate) const FRAME: usize = 512;
const EDGES: [usize; GROUPS + 1] = [
    0, 2, 4, 6, 8, 10, 12, 15, 18, 22, 26, 31, 37, 44, 52, 62, 74, 89, 107, 129, 156, 189, 229, 280,
];
const GROUPS: usize = 23;
// The step of each group compared with its loudness, and its kind.
const STEPS: [(usize, f32, usize); 4] = [(14, 0.5, 0), (18, 0.7, 1), (21, 1.0, 2), (23, 1.6, 3)];
const KINDS: usize = 4;
// Loudness goes in steps of 1.5 dB, from what 16 bits can hold up.
const LOUDEST: i32 = 63;

fn step_of(group: usize) -> (f32, usize) {
    let (_, step, kind) = STEPS
        .into_iter()
        .find(|step| group < step.0)
        .unwrap_or(STEPS[3]);
    (step, kind)
}

fn level(loudness: i32) -> f32 {
    2f32.powf(loudness as f32 / 4.0) / 32_768.0
}

/// Overlapping frames of samples to frequencies, and back.
struct Lapped {
    fourier: Complex,
    turn: Vec<[f32; 2]>,
    window: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Lapped {
    fn new() -> Self {
        let turn = (0..FRAME / 2)
            .map(|n| {
                let (s, c) = (-PI * (4 * n + 1) as f32 / (4 * FRAME) as f32).sin_cos();
                [c, s]
            })
            .collect();
        let window = (0..2 * FRAME)
            .map(|n| (PI * (n as f32 + 0.5) / (2 * FRAME) as f32).sin())
            .collect();
        Self {
            fourier: Complex::new(FRAME / 2),
            turn,
            window,
            re: vec![0.0; FRAME / 2],
            im: vec![0.0; FRAME / 2],
        }
    }

    // Undoes itself.
    fn cosines(&mut self, x: &mut [f32]) {
        for n in 0..FRAME / 2 {
            let [c, s] = self.turn[n];
            let (a, b) = (x[2 * n], x[FRAME - 1 - 2 * n]);
            self.re[n] = a * c - b * s;
            self.im[n] = a * s + b * c;
        }
        self.fourier.run(&mut self.re, &mut self.im);
        let scale = (2.0 / FRAME as f32).sqrt();
        for k in 0..FRAME / 2 {
            let [c, s] = self.turn[k];
            let (a, b) = (self.re[k], self.im[k]);
            x[2 * k] = (a * c - b * s) * scale;
            x[FRAME - 1 - 2 * k] = -(a * s + b * c) * scale;
        }
    }

    // Two frames of samples to one of frequencies.
    fn forward(&mut self, x: &[f32], out: &mut [f32]) {
        let half = FRAME / 2;
        let w = |i: usize| x[i] * self.window[i];
        for n in 0..half {
            out[n] = -w(3 * half - 1 - n) - w(3 * half + n);
            out[half + n] = w(n) - w(FRAME - 1 - n);
        }
        self.cosines(out);
    }

    // One frame of frequencies to samples. `late` is the half that the next
    // frame adds to.
    fn inverse(&mut self, x: &mut [f32], late: &mut [f32], out: &mut [f32]) {
        let half = FRAME / 2;
        self.cosines(x);
        for n in 0..half {
            out[n] = late[n] + x[half + n] * self.window[n];
            out[half + n] = late[half + n] - x[FRAME - 1 - n] * self.window[half + n];
        }
        for n in 0..half {
            late[n] = -x[half - 1 - n] * self.window[FRAME + n];
            late[half + n] = -x[n] * self.window[3 * half + n];
        }
    }
}

// How likely a 0 is, in 4096ths. It follows what it sees.
type Chance = u16;
const TOP: u32 = 1 << 24;

struct Writer {
    low: u64,
    range: u32,
    held: u8,
    waiting: u32,
    first: bool,
    out: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Self {
            low: 0,
            range: u32::MAX,
            held: 0,
            waiting: 0,
            first: true,
            out: Vec::new(),
        }
    }

    fn shift(&mut self) {
        if self.low < 0xFF00_0000 || self.low > 0xFFFF_FFFF {
            let carry = (self.low >> 32) as u8;
            if !self.first {
                self.out.push(self.held.wrapping_add(carry));
            }
            self.first = false;
            for _ in 0..self.waiting {
                self.out.push(0xFFu8.wrapping_add(carry));
            }
            self.waiting = 0;
            self.held = (self.low >> 24) as u8;
        } else {
            self.waiting += 1;
        }
        self.low = (self.low & 0x00FF_FFFF) << 8;
    }

    fn bit(&mut self, chance: &mut Chance, bit: bool) {
        let part = (self.range >> 12) * u32::from(*chance);
        if bit {
            self.low += u64::from(part);
            self.range -= part;
            *chance -= *chance >> 5;
        } else {
            self.range = part;
            *chance += (4096 - *chance) >> 5;
        }
        while self.range < TOP {
            self.range <<= 8;
            self.shift();
        }
    }

    fn plain(&mut self, bit: bool) {
        self.range >>= 1;
        if bit {
            self.low += u64::from(self.range);
        }
        while self.range < TOP {
            self.range <<= 8;
            self.shift();
        }
    }

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift();
        }
        // The reader takes missing bytes for zeros.
        while self.out.last() == Some(&0) {
            self.out.pop();
        }
        self.out
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    code: u32,
    range: u32,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut reader = Self {
            data,
            at: 0,
            code: 0,
            range: u32::MAX,
        };
        for _ in 0..4 {
            reader.shift();
        }
        reader
    }

    fn shift(&mut self) {
        let byte = self.data.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        self.code = self.code << 8 | u32::from(byte);
    }

    fn bit(&mut self, chance: &mut Chance) -> bool {
        let part = (self.range >> 12) * u32::from(*chance);
        let bit = self.code >= part;
        if bit {
            self.code -= part;
            self.range -= part;
            *chance -= *chance >> 5;
        } else {
            self.range = part;
            *chance += (4096 - *chance) >> 5;
        }
        while self.range < TOP {
            self.range <<= 8;
            self.shift();
        }
        bit
    }

    fn plain(&mut self) -> bool {
        self.range >>= 1;
        let bit = self.code >= self.range;
        if bit {
            self.code -= self.range;
        }
        while self.range < TOP {
            self.range <<= 8;
            self.shift();
        }
        bit
    }
}

// Either end of the way, so that both do the same.
trait Coder {
    fn bit(&mut self, chance: &mut Chance, bit: bool) -> bool;
    fn plain(&mut self, bit: bool) -> bool;
}

impl Coder for Writer {
    fn bit(&mut self, chance: &mut Chance, bit: bool) -> bool {
        Writer::bit(self, chance, bit);
        bit
    }

    fn plain(&mut self, bit: bool) -> bool {
        Writer::plain(self, bit);
        bit
    }
}

impl Coder for Reader<'_> {
    fn bit(&mut self, chance: &mut Chance, _: bool) -> bool {
        Reader::bit(self, chance)
    }

    fn plain(&mut self, _: bool) -> bool {
        Reader::plain(self)
    }
}

// What a voice is usually like, so that the first frame costs no more.
const AROUND: usize = 3;
const SIZES: usize = 14;

#[derive(Clone, Debug, PartialEq)]
struct Chances {
    // Loudness, against the group below it or the same one a frame ago.
    change: [[Chance; 12]; 2],
    // By kind and by how large the two frequencies before were.
    size: [[[Chance; SIZES]; AROUND]; KINDS],
}

const USUAL: Chances = Chances {
    change: [
        [
            2907, 943, 1006, 1005, 995, 994, 991, 997, 991, 988, 979, 987,
        ],
        [
            3095, 1282, 1118, 1112, 1030, 1052, 1040, 1020, 1019, 1029, 1028, 1024,
        ],
    ],
    size: [
        [
            [
                581, 962, 1066, 3074, 3133, 3283, 3283, 3283, 3283, 3283, 3283, 3283, 3283, 3283,
            ],
            [
                871, 1067, 1557, 2593, 3117, 3515, 3515, 3515, 3515, 3515, 3515, 3515, 3515, 3515,
            ],
            [
                1181, 1569, 2086, 3088, 3582, 3212, 3212, 3212, 3212, 3212, 3212, 3212, 3212, 3212,
            ],
        ],
        [
            [
                1513, 2535, 2582, 3078, 3166, 2253, 2253, 2253, 2253, 2253, 2253, 2253, 2253, 2253,
            ],
            [
                1517, 2566, 2566, 3080, 3520, 2532, 2532, 2532, 2532, 2532, 2532, 2532, 2532, 2532,
            ],
            [
                1548, 2568, 2733, 3082, 3452, 2817, 2817, 2817, 2817, 2817, 2817, 2817, 2817, 2817,
            ],
        ],
        [
            [
                2398, 3078, 3087, 3075, 2703, 2703, 2703, 2703, 2703, 2703, 2703, 2703, 2703, 2703,
            ],
            [
                2053, 3070, 3117, 3083, 3121, 3121, 3121, 3121, 3121, 3121, 3121, 3121, 3121, 3121,
            ],
            [
                1609, 3064, 3078, 3121, 3204, 2157, 2157, 2157, 2157, 2157, 2157, 2157, 2157, 2157,
            ],
        ],
        [
            [
                3150, 3564, 3279, 2526, 2526, 2526, 2526, 2526, 2526, 2526, 2526, 2526, 2526, 2526,
            ],
            [
                2048, 3585, 3585, 2610, 2610, 2610, 2610, 2610, 2610, 2610, 2610, 2610, 2610, 2610,
            ],
            [
                2155, 3563, 3585, 2397, 2397, 2397, 2397, 2397, 2397, 2397, 2397, 2397, 2397, 2397,
            ],
        ],
    ],
};

// A whole number: one bit for each step up to a limit, then its length.
fn number(coder: &mut impl Coder, chances: &mut [Chance], value: u32) -> u32 {
    let limit = chances.len() as u32;
    for i in 0..limit {
        if !coder.bit(&mut chances[i as usize], value > i) {
            return i;
        }
    }
    let rest = value.wrapping_sub(limit).wrapping_add(1);
    let mut length = 0;
    while length < 15 && coder.plain(rest >> (length + 1) != 0) {
        length += 1;
    }
    let mut out = 1;
    for i in (0..length).rev() {
        out = out << 1 | u32::from(coder.plain(rest >> i & 1 != 0));
    }
    out - 1 + limit
}

fn signed(coder: &mut impl Coder, chances: &mut [Chance], value: i32) -> i32 {
    let size = number(coder, chances, value.unsigned_abs()) as i32;
    if size != 0 && coder.plain(value < 0) {
        -size
    } else {
        size
    }
}

type Loudness = [i32; GROUPS];
type Steps = [i32; EDGES[GROUPS]];

fn frame(
    coder: &mut impl Coder,
    chances: &mut Chances,
    before: Option<&Loudness>,
    loud: &mut Loudness,
    steps: &mut Steps,
) {
    let mut last = 24;
    for group in 0..GROUPS {
        let (guess, kind) = match before {
            Some(before) => (before[group], 1),
            None => (last, 0),
        };
        let change = signed(coder, &mut chances.change[kind], loud[group] - guess);
        loud[group] = (guess + change).clamp(0, LOUDEST);
        last = loud[group];
    }
    let (mut one, mut two) = (0, 0);
    for group in 0..GROUPS {
        let (_, kind) = step_of(group);
        for step in &mut steps[EDGES[group]..EDGES[group + 1]] {
            if loud[group] == 0 {
                *step = 0;
            } else {
                let around = match 2 * one + two {
                    0 => 0,
                    1..=2 => 1,
                    _ => 2,
                };
                *step = signed(coder, &mut chances.size[kind][around], *step);
            }
            (two, one) = (one, step.abs());
        }
    }
}

pub(crate) struct Encoder {
    lapped: Lapped,
    kept: Vec<f32>,
}

impl Encoder {
    pub fn new() -> Self {
        Self {
            lapped: Lapped::new(),
            kept: vec![0.0; 2 * FRAME],
        }
    }

    // Whole frames to a packet, at least one.
    pub fn pack(&mut self, samples: &[f32]) -> Vec<u8> {
        let mut writer = Writer::new();
        let mut chances = USUAL;
        let mut before = None;
        for part in samples.as_chunks::<FRAME>().0 {
            self.kept.copy_within(FRAME.., 0);
            self.kept[FRAME..].copy_from_slice(part);
            let mut lines = [0.0; FRAME];
            self.lapped.forward(&self.kept, &mut lines);
            let mut loud: Loudness = [0; GROUPS];
            let mut steps: Steps = [0; EDGES[GROUPS]];
            for group in 0..GROUPS {
                let lines = &lines[EDGES[group]..EDGES[group + 1]];
                let power = lines.iter().map(|x| x * x).sum::<f32>() / lines.len() as f32;
                let size = (power.sqrt() * 32_768.0).max(1e-3);
                loud[group] = ((4.0 * size.log2()).round() as i32).clamp(0, LOUDEST);
                let scale = 1.0 / (level(loud[group]) * step_of(group).0);
                for (step, x) in steps[EDGES[group]..].iter_mut().zip(lines) {
                    let size = (x.abs() * scale + 0.4).min(4000.0) as i32;
                    *step = if *x < 0.0 { -size } else { size };
                }
            }
            frame(
                &mut writer,
                &mut chances,
                before.as_ref(),
                &mut loud,
                &mut steps,
            );
            before = Some(loud);
        }
        writer.finish()
    }
}

pub(crate) struct Decoder {
    lapped: Lapped,
    late: Vec<f32>,
    last: Vec<f32>,
    random: Random,
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            lapped: Lapped::new(),
            late: vec![0.0; FRAME],
            last: vec![0.0; FRAME],
            random: Random::new(1),
        }
    }

    // Adds so many frames from a packet.
    pub fn unpack(&mut self, packet: &[u8], frames: usize, out: &mut Vec<f32>) {
        let mut reader = Reader::new(packet);
        let mut chances = USUAL;
        let mut before = None;
        for _ in 0..frames {
            let mut loud: Loudness = [0; GROUPS];
            let mut steps: Steps = [0; EDGES[GROUPS]];
            frame(
                &mut reader,
                &mut chances,
                before.as_ref(),
                &mut loud,
                &mut steps,
            );
            let mut lines = [0.0; FRAME];
            for group in 0..GROUPS {
                if loud[group] == 0 {
                    continue;
                }
                let size = level(loud[group]) * step_of(group).0;
                for i in EDGES[group]..EDGES[group + 1] {
                    lines[i] = match steps[i] {
                        // Holes in the sound are heard, a little noise is not.
                        0 => self.random.even() * 0.3 * size,
                        step if step < 0 => (step as f32 + 0.06) * size,
                        step => (step as f32 - 0.06) * size,
                    };
                }
            }
            before = Some(loud);
            self.last.copy_from_slice(&lines);
            self.put(&mut lines, out);
        }
    }

    // Something in place of a lost frame, quieter each time.
    pub fn conceal(&mut self, out: &mut Vec<f32>) {
        let mut lines = [0.0; FRAME];
        for (line, last) in lines.iter_mut().zip(&mut self.last) {
            *last *= 0.6;
            *line = if self.random.bits() & 1 == 0 {
                *last
            } else {
                -*last
            };
        }
        self.put(&mut lines, out);
    }

    fn put(&mut self, lines: &mut [f32], out: &mut Vec<f32>) {
        let start = out.len();
        out.resize(start + FRAME, 0.0);
        self.lapped
            .inverse(lines, &mut self.late, &mut out[start..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(count: usize) -> Vec<f32> {
        let mut random = Random::new(3);
        (0..count).map(|_| random.even() * 0.3).collect()
    }

    #[test]
    fn frames_that_overlap_give_the_samples_back() {
        let mut lapped = Lapped::new();
        let samples = noise(FRAME * 6);
        let mut late = vec![0.0; FRAME];
        for i in 0..5 {
            let mut lines = vec![0.0; FRAME];
            lapped.forward(&samples[i * FRAME..(i + 2) * FRAME], &mut lines);
            let mut out = vec![0.0; FRAME];
            lapped.inverse(&mut lines, &mut late, &mut out);
            if i > 0 {
                for (a, b) in out.iter().zip(&samples[i * FRAME..]) {
                    assert!((a - b).abs() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn the_coder_reads_what_it_wrote() {
        let mut random = Random::new(5);
        let values: Vec<i32> = (0..5000)
            .map(|i| match i % 50 {
                0 => (random.bits() % 60_000) as i32 - 30_000,
                _ => (random.bits() % 5) as i32 - 2,
            })
            .collect();
        let mut writer = Writer::new();
        let mut chances = [2048; SIZES];
        for &value in &values {
            signed(&mut writer, &mut chances, value);
        }
        let data = writer.finish();
        let mut reader = Reader::new(&data);
        let mut chances = [2048; SIZES];
        for &value in &values {
            assert_eq!(signed(&mut reader, &mut chances, 0), value);
        }
    }

    #[test]
    fn a_packet_sounds_like_what_went_in() {
        // A voice of many harmonics that glides, over a little noise.
        let count = FRAME * 100;
        let mut phase = 0.0f32;
        let samples: Vec<f32> = noise(count)
            .into_iter()
            .enumerate()
            .map(|(i, x)| {
                let pitch = 120.0 + 40.0 * (i as f32 / 9000.0).sin();
                phase = (phase + pitch / 48_000.0).fract();
                let voice: f32 = (1..30)
                    .map(|k| (2.0 * PI * phase * k as f32).sin() / k as f32)
                    .sum();
                voice * 0.1 + x * 0.01
            })
            .collect();
        let (mut encoder, mut decoder) = (Encoder::new(), Decoder::new());
        let mut out = Vec::new();
        let mut size = 0;
        for part in samples.chunks(2 * FRAME) {
            let packet = encoder.pack(part);
            size += packet.len();
            decoder.unpack(&packet, 2, &mut out);
        }
        // It comes out one frame later.
        let (mut error, mut power) = (0.0, 0.0);
        for (a, b) in out[FRAME * 3..].iter().zip(&samples[FRAME * 2..]) {
            error += (a - b) * (a - b);
            power += b * b;
        }
        let quality = 10.0 * (power / error).log10();
        assert!(quality > 11.0, "{quality} dB");
        let rate = size as f32 * 8.0 / (count as f32 / 48_000.0);
        assert!(rate < 80_000.0, "{rate} bits each second");
    }

    #[test]
    fn rubbish_does_no_harm() {
        let mut random = Random::new(9);
        let mut decoder = Decoder::new();
        for length in 0..300 {
            let packet: Vec<u8> = (0..length).map(|_| random.bits() as u8).collect();
            let mut out = Vec::new();
            decoder.unpack(&packet, 2, &mut out);
            assert_eq!(out.len(), 2 * FRAME);
            assert!(out.iter().all(|x| x.is_finite()));
        }
    }

    #[test]
    fn silence_costs_nothing_and_a_gap_fades() {
        let mut encoder = Encoder::new();
        assert!(encoder.pack(&[0.0; 2 * FRAME]).len() < 12);
        let mut decoder = Decoder::new();
        let mut out = Vec::new();
        let packet = Encoder::new().pack(&noise(2 * FRAME));
        decoder.unpack(&packet, 2, &mut out);
        for _ in 0..8 {
            decoder.conceal(&mut out);
        }
        assert!(super::super::dsp::rms(&out[9 * FRAME..]) < 0.01);
    }
}
