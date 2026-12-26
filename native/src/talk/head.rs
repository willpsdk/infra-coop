//! What a head does to a sound on its way to each ear, by where it comes from.
//! Bill Gardner and Keith Martin of the MIT Media Lab measured it from 710
//! directions in 1994, with microphones in the ears of a dummy called KEMAR.
//! OpenAL Soft packed their measurements into the file that is read here.

use super::dsp::{BANDS, Bands, CENTRES, Fourier, RATE, SPEED, Spectrum};
use super::hulls::Vec3;
use std::f32::consts::PI;

pub(crate) const TAPS: usize = 64;
// Metres from the middle of a head to an ear.
pub(crate) const RADIUS: f32 = 0.0875;
const BLOCK: usize = 1024;
static MEASURED: &[u8] = include_bytes!("../../../assets/voice/head.mhr");

/// The logarithm of a filter's strength, as the cepstrum of the filter with the
/// least delay. Two of them added are the two filters one after the other, and
/// one between two others sounds like it is between them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape([f32; TAPS]);

impl Shape {
    pub const FLAT: Self = Self([0.0; TAPS]);

    pub fn add(&mut self, other: &Self, amount: f32) {
        for (x, y) in self.0.iter_mut().zip(&other.0) {
            *x += y * amount;
        }
    }

    pub fn taps(&self) -> [f32; TAPS] {
        let mut steps = [0.0; TAPS];
        for (i, step) in steps.iter_mut().enumerate() {
            *step = self.0[i] * i as f32;
        }
        let mut taps = [0.0; TAPS];
        taps[0] = self.0[0].exp();
        for i in 0..TAPS {
            if i > 0 {
                taps[i] /= i as f32;
            }
            let now = taps[i];
            for (tap, step) in taps[i + 1..].iter_mut().zip(&steps[1..]) {
                *tap += now * step;
            }
        }
        taps
    }
}

/// What a head does to sound from one direction, for the left and right ear.
#[derive(Clone, Copy)]
pub(crate) struct Ears {
    pub shapes: [Shape; 2],
    // How many samples later than at the middle of the head.
    pub late: [f32; 2],
}

// The directions at one height, from the front clockwise around.
struct Ring {
    first: usize,
    count: usize,
}

pub(crate) struct Head {
    rings: Vec<Ring>,
    // At the left ear. The right one is its mirror image.
    spots: Vec<Shape>,
    octaves: [Shape; BANDS],
}

impl Head {
    pub fn new() -> Self {
        let mut tools = Tools::new();
        let octaves = std::array::from_fn(|band| {
            tools.shape(|frequency| {
                let at = (frequency.max(1.0) / CENTRES[0]).log2();
                (1.0 - (at.clamp(0.0, BANDS as f32 - 1.0) - band as f32).abs()).max(0.0)
            })
        });
        let (rings, spots) = tools.read(MEASURED).unwrap_or_default();
        Self {
            rings,
            spots,
            octaves,
        }
    }

    // How strong each octave is, as pressure.
    pub fn octaves(&self, gains: &Bands) -> Shape {
        let mut sum = Shape::FLAT;
        for (gain, shape) in gains.iter().zip(&self.octaves) {
            sum.add(shape, gain.max(1e-6).ln());
        }
        sum
    }

    // For a direction as the head has it: forwards, to the left, and up.
    pub fn ears(&self, [ahead, left, up]: Vec3) -> Ears {
        let around = (-left).atan2(ahead) / (2.0 * PI);
        let around = if around.is_finite() { around } else { 0.0 };
        let up = up.clamp(-1.0, 1.0).asin() / PI + 0.5;
        Ears {
            shapes: [self.left(around, up), self.left(-around, up)],
            late: [left, -left].map(lateness),
        }
    }

    // `around` is in whole turns clockwise, `up` from 0 below to 1 above.
    fn left(&self, around: f32, up: f32) -> Shape {
        let mut sum = Shape::FLAT;
        let Some(last) = self.rings.len().checked_sub(1) else {
            return sum;
        };
        let row = up * last as f32;
        let low = (row as usize).min(last);
        for (i, amount) in [(low, low as f32 + 1.0 - row), (low + 1, row - low as f32)] {
            let Some(ring) = self.rings.get(i) else {
                continue;
            };
            let at = around.rem_euclid(1.0) * ring.count as f32;
            let part = at.fract();
            for (k, share) in [(at as usize, 1.0 - part), (at as usize + 1, part)] {
                sum.add(&self.spots[ring.first + k % ring.count], amount * share);
            }
        }
        sum
    }
}

// How much later sound gets around a head to the ear on a side of it, which is
// 1 straight towards where it comes from and -1 straight away from it.
fn lateness(side: f32) -> f32 {
    let off = side.clamp(-1.0, 1.0).acos();
    let path = if off < PI / 2.0 {
        -off.cos()
    } else {
        off - PI / 2.0
    };
    path * RADIUS / SPEED * RATE as f32
}

struct Tools {
    fourier: Fourier,
    spectrum: Spectrum,
    samples: Vec<f32>,
}

impl Tools {
    fn new() -> Self {
        Self {
            fourier: Fourier::new(BLOCK),
            spectrum: Spectrum::new(BLOCK / 2 + 1),
            samples: vec![0.0; BLOCK],
        }
    }

    // From the logarithm of the strength at each frequency.
    fn shape(&mut self, strength: impl Fn(f32) -> f32) -> Shape {
        self.spectrum.clear();
        for (i, x) in self.spectrum.re.iter_mut().enumerate() {
            *x = strength((i * RATE) as f32 / BLOCK as f32);
        }
        self.fourier.inverse(&self.spectrum, &mut self.samples);
        Shape(std::array::from_fn(|i| {
            // Fades out, or the cut would ripple through the spectrum.
            let fade = (0.5 * PI * i as f32 / TAPS as f32).cos().sqrt();
            self.samples[i] * if i == 0 { 1.0 } else { 2.0 * fade }
        }))
    }

    // A file of the kind OpenAL Soft keeps heads in: rings of directions from
    // the bottom up, and the answer of the left ear to a click from each.
    fn read(&mut self, file: &[u8]) -> Option<(Vec<Ring>, Vec<Shape>)> {
        let rest = file.strip_prefix(b"MinPHR03")?;
        let (head, rest) = rest.split_at_checked(10)?;
        let rate = u32::from_le_bytes(head[..4].try_into().ok()?);
        let (sides, length, heights) = (head[4], usize::from(head[5]), usize::from(head[9]));
        if rate as usize != RATE || sides != 0 || head[6] != 1 || length > BLOCK {
            return None;
        }
        let (counts, rest) = rest.split_at_checked(heights)?;
        let mut rings = Vec::new();
        let mut total = 0;
        for &count in counts {
            let count = usize::from(count);
            rings.push(Ring {
                first: total,
                count,
            });
            total += count;
        }
        let answers = rest.get(..total * length * 3)?;
        let bins = BLOCK / 2 + 1;
        let (mut powers, mut mean, mut room) = (Vec::new(), vec![0.0; bins], 0.0);
        for (row, ring) in rings.iter().enumerate() {
            let height = PI * (row as f32 / (heights - 1).max(1) as f32 - 0.5);
            let share = (height.cos() + 0.01) / ring.count as f32;
            for i in ring.first..ring.first + ring.count {
                self.samples.fill(0.0);
                let answer = answers[i * length * 3..][..length * 3].as_chunks::<3>();
                for (x, bytes) in self.samples.iter_mut().zip(answer.0) {
                    let whole = i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]);
                    *x = whole as f32 / i32::MAX as f32;
                }
                self.fourier.forward(&self.samples, &mut self.spectrum);
                let both = self.spectrum.re.iter().zip(&self.spectrum.im);
                let power: Vec<f32> = both.map(|(re, im)| re * re + im * im).collect();
                for (sum, x) in mean.iter_mut().zip(&power) {
                    *sum += share * x;
                }
                room += share;
                powers.push(power);
            }
        }
        // What is the same all around is not for the head to add: headphones
        // are made to sound right for it.
        let spots = powers.iter().map(|power| {
            self.shape(|frequency| {
                let i = (frequency.min(17_000.0) * BLOCK as f32 / RATE as f32).round() as usize;
                let level = 0.5 * ((power[i] + 1e-9) / (mean[i] / room + 1e-9)).ln();
                // A head is nothing to the lowest sounds.
                level * (frequency / 180.0).clamp(0.0, 1.0)
            })
        });
        let spots = spots.collect();
        Some((rings, spots))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(taps: &[f32; TAPS], frequency: f32) -> f32 {
        let step = 2.0 * PI * frequency / RATE as f32;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, tap) in taps.iter().enumerate() {
            re += tap * (step * i as f32).cos();
            im += tap * (step * i as f32).sin();
        }
        10.0 * (re * re + im * im).log10()
    }

    #[test]
    fn a_shape_has_the_strength_it_was_made_with() {
        let head = Head::new();
        let gains = [0.9, 0.9, 0.8, 0.7, 0.6, 0.5, 0.35, 0.2];
        let taps = head.octaves(&gains).taps();
        for band in 3..BANDS {
            let got = level(&taps, CENTRES[band]);
            let wanted = 20.0 * gains[band].log10();
            assert!((got - wanted).abs() < 1.0, "{band}: {got} {wanted}");
        }
        let half = head.octaves(&[0.5; BANDS]).taps();
        assert!((half[0] - 0.5).abs() < 1e-3 && half[1..].iter().all(|x| x.abs() < 1e-3));
    }

    #[test]
    fn sound_from_the_left_reaches_the_left_ear_first() {
        let head = Head::new();
        assert_eq!((head.rings.len(), head.spots.len()), (19, 828));
        let left = head.ears([0.0, 1.0, 0.0]);
        let between = (left.late[1] - left.late[0]) / RATE as f32 * 1e6;
        assert!((600.0..700.0).contains(&between), "{between}");
        let taps = left.shapes.map(|shape| shape.taps());
        let shade = level(&taps[0], 4000.0) - level(&taps[1], 4000.0);
        assert!(shade > 6.0, "{shade}");
        let right = head.ears([0.0, -1.0, 0.0]);
        assert_eq!(left.late[0], right.late[1]);
        assert_eq!(left.shapes[0].0, right.shapes[1].0);
        let front = head.ears([1.0, 0.0, 0.0]);
        assert_eq!(front.late[0], front.late[1]);
        // Sound from everywhere at once is as strong at each octave.
        for frequency in [500.0, 1000.0, 2000.0, 4000.0, 8000.0] {
            let mut random = crate::talk::dsp::Random::new(5);
            let mut sum = 0.0;
            for _ in 0..500 {
                let way = std::array::from_fn(|_| random.normal()[0]);
                let taps = head.ears(crate::talk::trace::unit(way)).shapes[0].taps();
                sum += 10f32.powf(level(&taps, frequency) / 10.0) / 500.0;
            }
            assert!((0.7..1.4).contains(&sum), "{frequency}: {sum}");
        }
    }
}
