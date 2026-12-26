//! Makes the most of what a microphone gives: takes out the hum of a computer,
//! tells whether somebody speaks, and brings everybody to about the same
//! loudness without making a whisper a shout.

use super::dsp::{Biquad, Fourier, RATE, Spectrum, decibels};
use std::f32::consts::PI;

const WINDOW: usize = 512;
const HOP: usize = WINDOW / 2;
const BINS: usize = WINDOW / 2 + 1;
// Blocks for each of the parts that the quietest moment is looked for in.
const PART: usize = 60;
const PARTS: usize = 5;
// How long speech goes on after it was last heard, in blocks of 5.3 ms.
const AFTER: usize = 75;

/// Takes out noise that stays the same, after Ephraim and Malah, and finds the
/// noise by its quietest moments, after Martin.
pub(crate) struct Cleaner {
    rumble: [Biquad; 2],
    fourier: Fourier,
    spectrum: Spectrum,
    window: Vec<f32>,
    // The samples that wait for a whole window, and what is still to be added.
    input: Vec<f32>,
    over: Vec<f32>,
    ready: Vec<f32>,
    smooth: Vec<f32>,
    least: Vec<[f32; PARTS]>,
    noise: Vec<f32>,
    before: Vec<f32>,
    count: usize,
    speech: usize,
}

impl Cleaner {
    pub fn new() -> Self {
        Self {
            rumble: [Biquad::high_pass(80.0, 0.54), Biquad::high_pass(80.0, 1.31)],
            fourier: Fourier::new(WINDOW),
            spectrum: Spectrum::new(BINS),
            window: (0..WINDOW)
                .map(|i| (PI * (i as f32 + 0.5) / WINDOW as f32).sin())
                .collect(),
            input: vec![0.0; HOP],
            over: vec![0.0; HOP],
            ready: Vec::new(),
            smooth: vec![0.0; BINS],
            least: vec![[f32::MAX; PARTS]; BINS],
            noise: vec![1e-7; BINS],
            before: vec![0.0; BINS],
            count: 0,
            speech: 0,
        }
    }

    // Whether somebody speaks, or did a moment ago.
    pub fn speaks(&self) -> bool {
        self.speech > 0
    }

    pub fn run(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        for &x in samples {
            let x = if x.is_finite() { x } else { 0.0 };
            let x = self.rumble.iter_mut().fold(x, |x, filter| filter.next(x));
            self.input.push(x);
            if self.input.len() == WINDOW {
                self.block();
                self.input.drain(..HOP);
            }
        }
        self.rumble.iter_mut().for_each(Biquad::settle);
        out.append(&mut self.ready);
    }

    fn block(&mut self) {
        let mut samples: Vec<f32> = self
            .input
            .iter()
            .zip(&self.window)
            .map(|(x, w)| x * w)
            .collect();
        self.fourier.forward(&samples, &mut self.spectrum);
        self.count += 1;
        let part = self.count / PART % PARTS;
        let begins = self.count.is_multiple_of(PART);
        let (mut said, mut bands) = (0.0, 0.0);
        let mut last = 1.0;
        for i in 0..BINS {
            let power = self.spectrum.re[i].powi(2) + self.spectrum.im[i].powi(2);
            self.smooth[i] = if self.count == 1 {
                power
            } else {
                self.smooth[i] + (power - self.smooth[i]) * 0.12
            };
            if begins {
                self.least[i][part] = f32::MAX;
            }
            self.least[i][part] = self.least[i][part].min(self.smooth[i]);
            let least = self.least[i].iter().copied().fold(f32::MAX, f32::min);
            // The quietest moment is below the middle of the noise.
            let noise = (least * 1.9).max(1e-9);
            self.noise[i] += (noise - self.noise[i]) * if self.count < 20 { 1.0 } else { 0.1 };
            let over = power / self.noise[i];
            let clear = 0.97 * self.before[i] + 0.03 * (over - 1.0).max(0.0);
            let clear = clear.max(0.01);
            let gain = (clear / (1.0 + clear)).max(0.09);
            self.before[i] = gain * gain * over.min(1e4);
            let gain = 0.5 * (gain + last);
            last = gain;
            self.spectrum.re[i] *= gain;
            self.spectrum.im[i] *= gain;
            let frequency = i * RATE / WINDOW;
            if (180..4200).contains(&frequency) {
                // How much likelier this is with somebody speaking than without.
                said += over.min(100.0) * clear / (1.0 + clear) - (1.0 + clear).ln();
                bands += 1.0;
            }
        }
        self.fourier.inverse(&self.spectrum, &mut samples);
        for (x, w) in samples.iter_mut().zip(&self.window) {
            *x *= w;
        }
        self.ready
            .extend(self.over.iter().zip(&samples).map(|(a, b)| a + b));
        self.over.copy_from_slice(&samples[HOP..]);
        let level = self.input[HOP..].iter().map(|x| x * x).sum::<f32>() / HOP as f32;
        let speaks = said / bands > 1.1 && level > decibels(-58.0).powi(2) && self.count > 12;
        self.speech = if speaks {
            AFTER
        } else {
            self.speech.saturating_sub(1)
        };
    }
}

/// Brings a voice to the loudness that all of them have. It takes its time, so
/// that whoever whispers is still quieter than whoever shouts.
pub(crate) struct Leveller {
    level: f32,
    heard: f32,
    gain: f32,
}

// How loud a voice should be while it speaks.
const WANTED: f32 = -21.0;

impl Leveller {
    pub fn new() -> Self {
        Self {
            level: 0.0,
            heard: 0.0,
            gain: 1.0,
        }
    }

    pub fn run(&mut self, samples: &mut [f32]) {
        let count = samples.len().max(1) as f32;
        let power = samples.iter().map(|x| x * x).sum::<f32>() / count;
        // The pauses say nothing about how loud somebody speaks.
        if power > decibels(-50.0).powi(2) && power > self.level * 0.06 {
            let time = count / RATE as f32;
            self.heard += time;
            // At first any word helps, later only what was said for a while.
            let slow = self.heard.clamp(0.25, 18.0);
            self.level += (power - self.level) * (time / slow).min(1.0);
        }
        let goal = if self.heard > 0.03 {
            (decibels(WANTED) / self.level.sqrt().max(1e-4)).clamp(0.25, 8.0)
        } else {
            1.0
        };
        let from = self.gain;
        self.gain += (goal - self.gain) * (count / RATE as f32 / 0.15).min(1.0);
        for (i, x) in samples.iter_mut().enumerate() {
            let y = *x * (from + (self.gain - from) * i as f32 / count);
            // Nothing louder than a shout.
            *x = if y.abs() > 0.6 {
                y.signum() * (0.6 + 0.35 * ((y.abs() - 0.6) / 0.35).tanh())
            } else {
                y
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::dsp::{Random, rms};

    // Something like a voice: a buzz whose overtones come and go.
    fn voice(i: usize, loud: f32) -> f32 {
        let t = i as f32 / RATE as f32;
        let word = (2.0 * PI * 3.0 * t).sin().max(0.0);
        let buzz: f32 = (1..20)
            .map(|k| (2.0 * PI * 140.0 * k as f32 * t).sin() / k as f32)
            .sum();
        loud * word * buzz
    }

    #[test]
    fn noise_goes_and_a_voice_stays() {
        let mut random = Random::new(9);
        let mut cleaner = Cleaner::new();
        let mut out = Vec::new();
        let hum = |random: &mut Random| 0.01 * random.normal()[0];
        let quiet: Vec<f32> = (0..RATE * 2).map(|_| hum(&mut random)).collect();
        cleaner.run(&quiet, &mut out);
        assert_eq!(out.len(), quiet.len() / HOP * HOP);
        assert!(!cleaner.speaks());
        let left = rms(&out[RATE..]);
        assert!(left < 0.3 * rms(&quiet), "{left}");
        let speech: Vec<f32> = (0..RATE * 2)
            .map(|i| voice(i, 0.1) + hum(&mut random))
            .collect();
        out.clear();
        let mut heard = 0;
        for part in speech.chunks(480) {
            cleaner.run(part, &mut out);
            heard += usize::from(cleaner.speaks());
        }
        assert!(heard > 170, "{heard}");
        let kept = rms(&out[RATE..]) / rms(&speech[RATE..]);
        assert!((0.8..1.1).contains(&kept), "{kept}");
        cleaner.run(&quiet[..RATE], &mut out);
        assert!(!cleaner.speaks());
    }

    #[test]
    fn everybody_ends_up_about_as_loud() {
        let end = |loud: f32| {
            let mut leveller = Leveller::new();
            let mut last = 0.0;
            for block in 0..400 {
                let mut part: Vec<f32> = (0..512).map(|i| voice(block * 512 + i, loud)).collect();
                leveller.run(&mut part);
                if block >= 200 {
                    last += rms(&part).powi(2) / 200.0;
                }
            }
            10.0 * last.log10()
        };
        let (quiet, loud) = (end(0.03), end(0.4));
        assert!((quiet - loud).abs() < 2.5, "{quiet} {loud}");
        assert!((quiet - WANTED).abs() < 5.0, "{quiet}");
    }

    #[test]
    fn a_whisper_stays_a_whisper() {
        let mut leveller = Leveller::new();
        let mut level = |loud: f32| {
            let mut sum = 0.0;
            for block in 0..180 {
                let mut part: Vec<f32> = (0..512).map(|i| voice(block * 512 + i, loud)).collect();
                leveller.run(&mut part);
                sum += rms(&part).powi(2) / 180.0;
            }
            10.0 * sum.log10()
        };
        for _ in 0..5 {
            level(0.15);
        }
        let speaks = level(0.15);
        let whispers = level(0.03);
        assert!(speaks - whispers > 9.0, "{speaks} {whispers}");
    }
}
