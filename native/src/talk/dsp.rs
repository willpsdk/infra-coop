//! The arithmetic of sound: Fourier transforms, filters, delays and noise.

use std::f32::consts::PI;

// What everything here runs at, in samples each second.
pub(crate) const RATE: usize = 48_000;
// Metres that sound covers each second, at 20 degrees.
pub(crate) const SPEED: f32 = 343.2;

pub(crate) fn decibels(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[cfg(test)]
pub(crate) fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
}

/// A fast Fourier transform of complex numbers, whose parts are kept apart.
pub(crate) struct Complex {
    size: usize,
    turn: Vec<[f32; 2]>,
    spare: [Vec<f32>; 2],
}

impl Complex {
    pub fn new(size: usize) -> Self {
        debug_assert!(size.is_power_of_two());
        let turn = (0..size / 2)
            .map(|i| {
                let angle = -2.0 * std::f64::consts::PI * i as f64 / size as f64;
                [angle.cos() as f32, angle.sin() as f32]
            })
            .collect();
        Self {
            size,
            turn,
            spare: [vec![0.0; size], vec![0.0; size]],
        }
    }

    // Stockham's way, which leaves everything in its place without a sort.
    pub fn run(&mut self, re: &mut [f32], im: &mut [f32]) {
        let [other_re, other_im] = &mut self.spare;
        let (re, im) = (&mut re[..self.size], &mut im[..self.size]);
        let mut from = (re, im);
        let mut to = (&mut other_re[..], &mut other_im[..]);
        let (mut length, mut stride) = (self.size, 1);
        let mut swapped = false;
        while length > 1 {
            let half = length / 2;
            for p in 0..half {
                let [c, s] = self.turn[p * stride];
                let (a, b) = (p * stride, (p + half) * stride);
                let (even, odd) = (2 * p * stride, (2 * p + 1) * stride);
                let (ar, ai) = (&from.0[a..a + stride], &from.1[a..a + stride]);
                let (br, bi) = (&from.0[b..b + stride], &from.1[b..b + stride]);
                let (er, or) = to.0[even..odd + stride].split_at_mut(stride);
                let (ei, oi) = to.1[even..odd + stride].split_at_mut(stride);
                for q in 0..stride {
                    er[q] = ar[q] + br[q];
                    ei[q] = ai[q] + bi[q];
                    let (dr, di) = (ar[q] - br[q], ai[q] - bi[q]);
                    or[q] = dr * c - di * s;
                    oi[q] = dr * s + di * c;
                }
            }
            std::mem::swap(&mut from, &mut to);
            swapped = !swapped;
            length = half;
            stride *= 2;
        }
        if swapped {
            to.0.copy_from_slice(from.0);
            to.1.copy_from_slice(from.1);
        }
    }
}

/// The spectrum of real samples: one more than half as many complex numbers.
#[derive(Clone, Default)]
pub(crate) struct Spectrum {
    pub re: Vec<f32>,
    pub im: Vec<f32>,
}

impl Spectrum {
    pub fn new(bins: usize) -> Self {
        Self {
            re: vec![0.0; bins],
            im: vec![0.0; bins],
        }
    }

    pub fn clear(&mut self) {
        self.re.fill(0.0);
        self.im.fill(0.0);
    }

    pub fn add_product(&mut self, a: &Spectrum, b: &Spectrum) {
        let n = self.re.len();
        let (re, im) = (&mut self.re[..n], &mut self.im[..n]);
        let (ar, ai) = (&a.re[..n], &a.im[..n]);
        let (br, bi) = (&b.re[..n], &b.im[..n]);
        for i in 0..n {
            re[i] += ar[i] * br[i] - ai[i] * bi[i];
            im[i] += ar[i] * bi[i] + ai[i] * br[i];
        }
    }
}

/// The Fourier transform of real samples, and back again.
pub(crate) struct Fourier {
    half: Complex,
    turn: Vec<[f32; 2]>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Fourier {
    pub fn new(size: usize) -> Self {
        let half = size / 2;
        let turn = (0..=half / 2)
            .map(|i| {
                let angle = -2.0 * std::f64::consts::PI * i as f64 / size as f64;
                [angle.cos() as f32, angle.sin() as f32]
            })
            .collect();
        Self {
            half: Complex::new(half),
            turn,
            re: vec![0.0; half],
            im: vec![0.0; half],
        }
    }

    pub fn bins(&self) -> usize {
        self.half.size + 1
    }

    pub fn forward(&mut self, samples: &[f32], out: &mut Spectrum) {
        let n = self.half.size;
        for (i, pair) in samples[..2 * n].as_chunks::<2>().0.iter().enumerate() {
            self.re[i] = pair[0];
            self.im[i] = pair[1];
        }
        self.half.run(&mut self.re, &mut self.im);
        let (re, im) = (&self.re, &self.im);
        out.re[0] = re[0] + im[0];
        out.im[0] = 0.0;
        out.re[n] = re[0] - im[0];
        out.im[n] = 0.0;
        for k in 1..=n / 2 {
            let m = n - k;
            let [c, s] = self.turn[k];
            let (er, ei) = (0.5 * (re[k] + re[m]), 0.5 * (im[k] - im[m]));
            let (or, oi) = (0.5 * (im[k] + im[m]), -0.5 * (re[k] - re[m]));
            let (tr, ti) = (or * c - oi * s, or * s + oi * c);
            out.re[k] = er + tr;
            out.im[k] = ei + ti;
            out.re[m] = er - tr;
            out.im[m] = ti - ei;
        }
    }

    // What `forward` made, back into samples.
    pub fn inverse(&mut self, input: &Spectrum, samples: &mut [f32]) {
        let n = self.half.size;
        let scale = 1.0 / n as f32;
        let (re, im) = (&input.re, &input.im);
        self.re[0] = 0.5 * (re[0] + re[n]) * scale;
        self.im[0] = -0.5 * (re[0] - re[n]) * scale;
        for k in 1..=n / 2 {
            let m = n - k;
            let [c, s] = self.turn[k];
            let (er, ei) = (0.5 * (re[k] + re[m]), 0.5 * (im[k] - im[m]));
            let (dr, di) = (0.5 * (re[k] - re[m]), 0.5 * (im[k] + im[m]));
            // The odd samples, turned back.
            let (or, oi) = (dr * c + di * s, di * c - dr * s);
            // Conjugated, so that the forward transform does for both.
            self.re[k] = (er - oi) * scale;
            self.im[k] = -(ei + or) * scale;
            self.re[m] = (er + oi) * scale;
            self.im[m] = -(or - ei) * scale;
        }
        self.half.run(&mut self.re, &mut self.im);
        for (i, pair) in samples[..2 * n]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            pair[0] = self.re[i];
            pair[1] = -self.im[i];
        }
    }
}

/// A filter with two poles and two zeros.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn made(b: [f32; 3], a: [f32; 3]) -> Self {
        Self {
            b: b.map(|x| x / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            z: [0.0; 2],
        }
    }

    fn angle(frequency: f32, q: f32) -> (f32, f32) {
        let w = 2.0 * PI * (frequency / RATE as f32).clamp(0.0001, 0.49);
        (w.cos(), w.sin() / (2.0 * q))
    }

    pub fn low_pass(frequency: f32, q: f32) -> Self {
        let (c, alpha) = Self::angle(frequency, q);
        let b = (1.0 - c) / 2.0;
        Self::made([b, 1.0 - c, b], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn high_pass(frequency: f32, q: f32) -> Self {
        let (c, alpha) = Self::angle(frequency, q);
        let b = (1.0 + c) / 2.0;
        Self::made([b, -(1.0 + c), b], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn peak(frequency: f32, q: f32, db: f32) -> Self {
        let (c, alpha) = Self::angle(frequency, q);
        let a = 10f32.powf(db / 40.0);
        Self::made(
            [1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a],
        )
    }

    pub fn next(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    // Numbers too small to hear are slow to calculate with.
    pub fn settle(&mut self) {
        for z in &mut self.z {
            if z.abs() < 1e-20 {
                *z = 0.0;
            }
        }
    }
}

/// Raises or lowers everything above a frequency, gently.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Shelf {
    pub b0: f32,
    pub b1: f32,
    pub a1: f32,
}

impl Shelf {
    // `gain` is how much more passes far above the frequency than far below it.
    pub fn new(frequency: f32, gain: f32) -> Self {
        let k = (PI * frequency / RATE as f32).tan();
        // The middle of the change is at the frequency itself.
        let root = gain.max(1e-4).sqrt();
        let (zero, pole) = (k / root, k * root);
        // H(s) = gain * (s + zero) / (s + pole), which is 1 at the bottom.
        let scale = 1.0 / (1.0 + pole);
        Self {
            b0: gain.max(1e-4) * (1.0 + zero) * scale,
            b1: gain.max(1e-4) * (zero - 1.0) * scale,
            a1: (pole - 1.0) * scale,
        }
    }
}

/// Octaves around 63, 125, 250, 500, 1000, 2000, 4000 and 8000 Hz.
pub(crate) const BANDS: usize = 8;
pub(crate) type Bands = [f32; BANDS];
pub(crate) const CENTRES: Bands = [63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];

/// Lets each octave through by its own amount.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Octaves {
    gain: f32,
    shelves: [Shelf; BANDS - 1],
}

impl Default for Octaves {
    fn default() -> Self {
        Self::new(&[0.0; BANDS])
    }
}

impl Octaves {
    pub fn new(gains: &Bands) -> Self {
        // A step of any size between neighbours would need a steeper filter.
        let mut smooth = gains.map(|gain| gain.max(1e-5));
        for i in 1..BANDS {
            smooth[i] = smooth[i].min(smooth[i - 1] * 8.0);
        }
        for i in (1..BANDS).rev() {
            smooth[i - 1] = smooth[i - 1].min(smooth[i] * 8.0);
        }
        Self {
            gain: if smooth[0] <= 1e-5 { 0.0 } else { smooth[0] },
            shelves: std::array::from_fn(|i| {
                Shelf::new(
                    CENTRES[i] * std::f32::consts::SQRT_2,
                    smooth[i + 1] / smooth[i],
                )
            }),
        }
    }

    // From one setting to the next over the samples, without a click.
    pub fn run(from: &Self, to: &Self, state: &mut [[f32; 2]; BANDS - 1], samples: &mut [f32]) {
        let step = 1.0 / samples.len().max(1) as f32;
        let mut now = from.gain;
        let gain = (to.gain - from.gain) * step;
        for x in samples.iter_mut() {
            now += gain;
            *x *= now;
        }
        for (i, z) in state.iter_mut().enumerate() {
            let (a, b) = (from.shelves[i], to.shelves[i]);
            let d = [
                (b.b0 - a.b0) * step,
                (b.b1 - a.b1) * step,
                (b.a1 - a.a1) * step,
            ];
            let (mut b0, mut b1, mut a1) = (a.b0, a.b1, a.a1);
            let [mut x1, mut y1] = *z;
            for x in samples.iter_mut() {
                b0 += d[0];
                b1 += d[1];
                a1 += d[2];
                let y = b0 * *x + b1 * x1 - a1 * y1;
                x1 = *x;
                y1 = y;
                *x = y;
            }
            *z = [x1, if y1.abs() < 1e-20 { 0.0 } else { y1 }];
        }
    }
}

/// Remembers the last samples, for reading them back later.
pub(crate) struct Delay {
    samples: Vec<f32>,
    mask: usize,
    next: usize,
}

impl Delay {
    pub fn new(length: usize) -> Self {
        let size = length.next_power_of_two();
        Self {
            samples: vec![0.0; size],
            mask: size - 1,
            next: 0,
        }
    }

    pub fn length(&self) -> f32 {
        (self.mask - 4) as f32
    }

    pub fn write(&mut self, samples: &[f32]) {
        for &x in samples {
            self.samples[self.next & self.mask] = x;
            self.next = self.next.wrapping_add(1);
        }
    }

    // Adds what was written so many samples ago, for the block written last. The
    // delay glides from one value to the other, as it does while one walks.
    pub fn read(&self, from: f32, to: f32, out: &mut [f32]) {
        let count = out.len();
        let step = (to - from) / count.max(1) as f32;
        let start = self.next.wrapping_sub(count);
        let limit = self.length();
        for (i, x) in out.iter_mut().enumerate() {
            let back = (from + step * (i + 1) as f32).clamp(1.0, limit);
            let whole = back as usize;
            let part = back - whole as f32;
            let at = start.wrapping_add(i).wrapping_sub(whole);
            let get = |k: usize| self.samples[at.wrapping_add(k).wrapping_sub(2) & self.mask];
            // Four points, of which the sample sought is between the middle two.
            let (y0, y1, y2, y3) = (get(3), get(2), get(1), get(0));
            let c1 = 0.5 * (y2 - y0);
            let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
            let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
            *x += ((c3 * part + c2) * part + c1) * part + y1;
        }
    }
}

/// Random numbers, the same ones every time.
#[derive(Clone)]
pub(crate) struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn bits(&mut self) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    // From 0 up to 1.
    pub fn part(&mut self) -> f32 {
        (self.bits() >> 8) as f32 / 16_777_216.0
    }

    // From -1 to 1.
    pub fn even(&mut self) -> f32 {
        self.part() * 2.0 - 1.0
    }

    // Two independent ones around 0, with an average square of 1.
    pub fn normal(&mut self) -> [f32; 2] {
        let radius = (-2.0 * (1.0 - self.part()).max(1e-9).ln()).sqrt();
        let (s, c) = (2.0 * PI * self.part()).sin_cos();
        [radius * c, radius * s]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(count: usize) -> Vec<f32> {
        let mut random = Random::new(7);
        (0..count).map(|_| random.even()).collect()
    }

    #[test]
    fn a_transform_finds_a_tone_and_goes_back() {
        let mut fourier = Fourier::new(256);
        let tone: Vec<f32> = (0..256)
            .map(|i| (2.0 * PI * 20.0 * i as f32 / 256.0).cos())
            .collect();
        let mut spectrum = Spectrum::new(fourier.bins());
        fourier.forward(&tone, &mut spectrum);
        for k in 0..fourier.bins() {
            let size = spectrum.re[k].hypot(spectrum.im[k]);
            let wanted = if k == 20 { 128.0 } else { 0.0 };
            assert!((size - wanted).abs() < 0.01, "{k}: {size}");
        }
        for size in [64, 128, 1024, 8192] {
            let mut fourier = Fourier::new(size);
            let samples = noise(size);
            let mut spectrum = Spectrum::new(fourier.bins());
            fourier.forward(&samples, &mut spectrum);
            let mut back = vec![0.0; size];
            fourier.inverse(&spectrum, &mut back);
            for (a, b) in samples.iter().zip(&back) {
                assert!((a - b).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn a_product_of_spectra_is_a_convolution() {
        let mut fourier = Fourier::new(64);
        let (a, b) = (noise(32), noise(20));
        let mut padded = [vec![0.0; 64], vec![0.0; 64]];
        padded[0][..32].copy_from_slice(&a);
        padded[1][..20].copy_from_slice(&b);
        let mut spectra = [Spectrum::new(33), Spectrum::new(33), Spectrum::new(33)];
        fourier.forward(&padded[0], &mut spectra[0]);
        fourier.forward(&padded[1], &mut spectra[1]);
        let [x, y, z] = &mut spectra;
        z.add_product(x, y);
        let mut got = vec![0.0; 64];
        fourier.inverse(z, &mut got);
        for (n, got) in got.iter().enumerate() {
            let wanted: f32 = (0..32)
                .filter(|&i| n >= i && n - i < 20)
                .map(|i| a[i] * b[n - i])
                .sum();
            assert!((got - wanted).abs() < 1e-4);
        }
    }

    fn gain_at(frequency: f32, mut run: impl FnMut(&mut [f32])) -> f32 {
        let mut tone: Vec<f32> = (0..RATE / 2)
            .map(|i| (2.0 * PI * frequency * i as f32 / RATE as f32).sin())
            .collect();
        run(&mut tone);
        rms(&tone[RATE / 4..]) * std::f32::consts::SQRT_2
    }

    #[test]
    fn octaves_pass_what_they_are_told() {
        let gains = [1.0, 0.8, 0.6, 0.5, 0.4, 0.2, 0.1, 0.05];
        let filter = Octaves::new(&gains);
        for (i, wanted) in gains.into_iter().enumerate() {
            let got = gain_at(CENTRES[i], |x| {
                Octaves::run(&filter, &filter, &mut Default::default(), x)
            });
            let off = 20.0 * (got / wanted).log10();
            assert!(off.abs() < 3.0, "{} Hz is off by {off} dB", CENTRES[i]);
        }
        let silent = Octaves::default();
        let got = gain_at(500.0, |x| {
            Octaves::run(&silent, &silent, &mut Default::default(), x)
        });
        assert_eq!(got, 0.0);
    }

    #[test]
    fn a_delay_gives_back_what_it_got() {
        let mut delay = Delay::new(1000);
        let samples = noise(600);
        delay.write(&samples);
        let mut out = vec![0.0; 100];
        delay.read(50.0, 50.0, &mut out);
        for (i, x) in out.iter().enumerate() {
            assert!((x - samples[500 - 50 + i]).abs() < 1e-5);
        }
        // Halfway between two samples of something smooth.
        let mut delay = Delay::new(1000);
        let wave = |t: f32| (t * 0.1).sin();
        delay.write(&(0..600).map(|i| wave(i as f32)).collect::<Vec<_>>());
        let mut out = vec![0.0; 10];
        delay.read(20.5, 20.5, &mut out);
        for (i, x) in out.iter().enumerate() {
            assert!((x - wave(590.0 + i as f32 - 20.5)).abs() < 1e-3);
        }
    }

    #[test]
    fn a_shelf_only_changes_the_top() {
        let shelf = Shelf::new(1000.0, 0.25);
        let run = |samples: &mut [f32]| {
            let (mut x1, mut y1) = (0.0, 0.0);
            for x in samples {
                let y = shelf.b0 * *x + shelf.b1 * x1 - shelf.a1 * y1;
                (x1, y1, *x) = (*x, y, y);
            }
        };
        assert!((gain_at(30.0, run) - 1.0).abs() < 0.02);
        assert!((gain_at(1000.0, run) - 0.5).abs() < 0.02);
        assert!((gain_at(18_000.0, run) - 0.25).abs() < 0.03);
    }
}
