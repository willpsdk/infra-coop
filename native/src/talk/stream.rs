//! What comes in from one other player: pieces of a voice that arrive too early,
//! too late, in the wrong order or not at all, made into a steady stream again.

use super::codec::{Decoder, FRAME};
use super::dsp::RATE;
use std::collections::{BTreeMap, VecDeque};

/// A piece of a voice.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Piece {
    // So many frames as our own coder packs them.
    Packed(Vec<u8>, usize),
    Samples(Vec<f32>),
    // Nobody spoke for so many samples.
    Silence(usize),
}

impl Piece {
    fn length(&self) -> usize {
        match self {
            Self::Packed(_, frames) => frames * FRAME,
            Self::Samples(samples) => samples.len(),
            Self::Silence(length) => *length,
        }
    }
}

struct Waiting {
    piece: Piece,
    // Whether the button of the radio was down, and whether nothing follows.
    pressed: bool,
    last: bool,
}

// In samples: the least and the most that is kept in hand.
const LEAST: usize = RATE * 45 / 1000;
const MOST: usize = RATE * 300 / 1000;
const GIVE_UP: usize = 4;
// What is further behind than this is not worth hearing any more.
const BEHIND: usize = RATE * 6 / 10;
// To catch up, one period of the voice at a time is left out: how long that can
// be, how long the two ends overlap, and how often it is done.
const PERIODS: std::ops::RangeInclusive<usize> = RATE / 400..=RATE / 66;
const OVERLAP: usize = RATE / 100;
const OFTEN: usize = RATE / 30;

pub(crate) struct Stream {
    decoder: Decoder,
    waiting: BTreeMap<u32, Waiting>,
    next: Option<u32>,
    // The last piece of what was said before.
    over: Option<u32>,
    // Decoded but not played yet, and for how many of them the button was down.
    ready: VecDeque<f32>,
    buttons: VecDeque<(usize, bool)>,
    pressed: bool,
    playing: bool,
    ending: bool,
    // The length of the last piece, and how many in a row were missing.
    usual: usize,
    lost: usize,
    // How long pieces have been late lately, in samples.
    spread: f32,
    waited: usize,
    fade: f32,
    // The end of the last piece that came as samples.
    end: Vec<f32>,
    // The least there was in hand lately, and for how many samples.
    least: usize,
    watched: usize,
    // How much has still to be left out, and how long ago the last part was.
    late: usize,
    left_out: usize,
}

impl Stream {
    pub fn new() -> Self {
        Self {
            decoder: Decoder::new(),
            waiting: BTreeMap::new(),
            next: None,
            over: None,
            ready: VecDeque::new(),
            buttons: VecDeque::new(),
            pressed: false,
            playing: false,
            ending: false,
            usual: 2 * FRAME,
            lost: 0,
            spread: LEAST as f32,
            waited: 0,
            fade: 0.0,
            end: Vec::new(),
            least: usize::MAX,
            watched: 0,
            late: 0,
            left_out: 0,
        }
    }

    pub fn push(&mut self, number: u32, piece: Piece, pressed: bool, last: bool) {
        if let Some(next) = self.next {
            if number.wrapping_add(500) < next {
                // Somebody began anew.
                self.waiting.clear();
                self.next = None;
                self.playing = false;
            } else if number < next {
                // Too late, so a little more is kept in hand from now on.
                self.spread = (self.spread + 480.0).min(MOST as f32);
                return;
            }
        }
        if let Some(over) = self.over
            && over.wrapping_sub(number) < 500
        {
            // It belongs to something that has ended already.
            return;
        }
        self.waiting.insert(
            number,
            Waiting {
                piece,
                pressed,
                last,
            },
        );
        // Nobody can be that far behind.
        while self.waiting.len() > 100 {
            self.waiting.pop_first();
            self.next = None;
        }
    }

    fn in_hand(&self) -> usize {
        let waiting: usize = self.waiting.values().map(|one| one.piece.length()).sum();
        self.ready.len() + waiting
    }

    // The next samples, and whether the button of the radio is down.
    pub fn play(&mut self, out: &mut [f32]) -> bool {
        out.fill(0.0);
        if !self.playing {
            if self.waiting.is_empty() {
                self.waited = 0;
                return false;
            }
            self.waited += out.len();
            let enough = self.in_hand().max(self.waited) as f32 >= self.spread;
            if !enough && !self.waiting.values().any(|one| one.last) {
                return false;
            }
            while self.in_hand() > self.spread as usize + BEHIND && self.waiting.len() > 1 {
                self.waiting.pop_first();
            }
            self.playing = true;
            self.ending = false;
            self.late = 0;
            self.least = usize::MAX;
            self.watched = 0;
            self.waited = 0;
            self.lost = 0;
            self.fade = 0.0;
            self.next = self.waiting.keys().next().copied();
            self.spread = (self.spread - 60.0).max(LEAST as f32);
        }
        while self.ready.len() < out.len() && !self.ending {
            self.take();
        }
        self.catch_up(out.len());
        for x in out.iter_mut() {
            let Some(sample) = self.ready.pop_front() else {
                break;
            };
            self.fade = (self.fade + 0.01).min(1.0);
            *x = sample * self.fade;
        }
        let mut count = out.len();
        while let Some((left, pressed)) = self.buttons.front_mut() {
            self.pressed = *pressed;
            if *left > count {
                *left -= count;
                break;
            }
            count -= *left;
            self.buttons.pop_front();
        }
        if self.ending && self.ready.is_empty() {
            self.playing = false;
            self.pressed = false;
            self.next = None;
            self.buttons.clear();
            self.decoder = Decoder::new();
        }
        self.pressed
    }

    // Two computers never count samples at quite the same speed, and a piece
    // that was held up lets others pile up behind it. A voice repeats itself
    // many times a second, so a little of that can go without being missed.
    fn catch_up(&mut self, length: usize) {
        let hand = self.in_hand().saturating_sub(length);
        self.least = self.least.min(hand);
        self.watched += length;
        self.left_out += length;
        if self.late == 0 && self.watched >= RATE / 2 {
            self.late = self.least.saturating_sub(self.spread as usize);
            self.least = usize::MAX;
            self.watched = 0;
        }
        if self.late < OVERLAP || hand <= self.spread as usize {
            self.late = 0;
            return;
        }
        if self.left_out < OFTEN {
            return;
        }
        let whole = length + PERIODS.end() + OVERLAP;
        while self.ready.len() < whole {
            let there = self.waiting.contains_key(&self.next.unwrap_or(0));
            if !there || self.ending {
                return;
            }
            self.take();
        }
        let count = period(&self.ready.make_contiguous()[length..whole]);
        for i in 0..OVERLAP {
            let part = i as f32 / OVERLAP as f32;
            let later = self.ready[length + count + i];
            let now = &mut self.ready[length + i];
            *now += (later - *now) * part;
        }
        let from = length + OVERLAP;
        self.ready.drain(from..from + count);
        self.forget_buttons(from, count);
        self.late = self.late.saturating_sub(count);
        self.left_out = 0;
        self.least = usize::MAX;
        self.watched = 0;
    }

    // As many samples as this are not there any more.
    fn forget_buttons(&mut self, mut from: usize, mut count: usize) {
        for (length, _) in &mut self.buttons {
            let here = length.saturating_sub(from).min(count);
            from = from.saturating_sub(*length);
            *length -= here;
            count -= here;
        }
    }

    fn take(&mut self) {
        let next = self.next.unwrap_or(0);
        self.next = Some(next.wrapping_add(1));
        let mut samples = Vec::new();
        let pressed;
        match self.waiting.remove(&next) {
            Some(one) => {
                self.lost = 0;
                self.usual = one.piece.length().clamp(FRAME, 4 * FRAME);
                match one.piece {
                    Piece::Packed(data, frames) => self.decoder.unpack(&data, frames, &mut samples),
                    Piece::Samples(all) => {
                        self.end = all[all.len().saturating_sub(RATE / 100)..].to_vec();
                        samples = all;
                    }
                    Piece::Silence(length) => samples.resize(length, 0.0),
                }
                pressed = one.pressed;
                self.ending = one.last;
                if one.last {
                    self.over = Some(next);
                }
            }
            None => {
                self.lost += 1;
                pressed = self.pressed;
                if self.waiting.is_empty() {
                    // Not there yet. The number is still waited for.
                    self.next = Some(next);
                    self.spread = (self.spread + 240.0).min(MOST as f32);
                }
                if self.lost > GIVE_UP {
                    self.ending = true;
                }
                while samples.len() < self.usual {
                    self.decoder.conceal(&mut samples);
                }
                // Samples have nothing to go on with but their own end, which
                // is played backwards while it fades.
                let count = self.end.len() as f32;
                for (i, (x, y)) in samples.iter_mut().zip(self.end.drain(..).rev()).enumerate() {
                    *x += y * (1.0 - i as f32 / count);
                }
            }
        }
        self.buttons.push_back((samples.len(), pressed));
        self.ready.extend(samples);
    }
}

// After how many samples a voice looks most like it does at the start.
fn period(sound: &[f32]) -> usize {
    let like = |by: usize| {
        let (mut both, mut one) = (0.0, 1e-9);
        for (x, y) in sound[..OVERLAP].iter().zip(&sound[by..]).step_by(3) {
            both += x * y;
            one += y * y;
        }
        both / f32::sqrt(one)
    };
    let mut best = (0.0, *PERIODS.end());
    for by in PERIODS.step_by(2) {
        let like = like(by);
        if like > best.0 {
            best = (like, by);
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(number: u32) -> Piece {
        Piece::Samples(vec![number as f32 + 1.0; 1024])
    }

    #[test]
    fn pieces_come_out_in_order() {
        let mut stream = Stream::new();
        let mut heard = Vec::new();
        let mut buttons = Vec::new();
        for step in 0..80u32 {
            // One piece every second block, now and then two in the wrong order.
            if step % 2 == 0 && step < 40 {
                let number = step / 2;
                let number = if number % 6 == 3 {
                    number + 1
                } else if number % 6 == 4 {
                    number - 1
                } else {
                    number
                };
                stream.push(number, piece(number), number >= 10, number == 19);
            }
            let mut out = [0.0; 512];
            buttons.push(stream.play(&mut out));
            heard.extend(out);
        }
        let begins = heard.iter().position(|x| *x != 0.0).unwrap();
        assert!(begins <= RATE / 10, "{begins}");
        for number in 0..20 {
            let middle = heard[begins + number * 1024 + 512];
            assert!(
                (middle - number as f32 - 1.0).abs() < 1e-3,
                "{number}: {middle}"
            );
        }
        assert!(heard[begins + 20 * 1024..].iter().all(|x| *x == 0.0));
        let down = buttons.iter().position(|x| *x).unwrap() * 512;
        assert!(down.abs_diff(begins + 10 * 1024) <= 512);
        assert!(!buttons[79]);
    }

    #[test]
    fn it_catches_up_after_a_hold_up() {
        // Nothing for a while, and then all of it at once: as much as a short
        // hitch holds up, and as much as a level that is being loaded.
        for held in [30, 400] {
            let mut stream = Stream::new();
            let mut number = 0;
            let mut hands = Vec::new();
            let mut quiet = 0;
            for step in 0..1200u32 {
                if step % 2 == 0 && !(200..200 + held).contains(&step) {
                    let more = if step == 200 + held { held / 2 } else { 0 };
                    for _ in 0..=more {
                        let sound = (0..1024).map(|i| ((number * 1024 + i) as f32 * 0.03).sin());
                        let pressed = number >= 500;
                        stream.push(number, Piece::Samples(sound.collect()), pressed, false);
                        number += 1;
                    }
                }
                let mut out = [0.0; 512];
                stream.play(&mut out);
                let total: usize = stream.buttons.iter().map(|(length, _)| length).sum();
                assert_eq!(total, stream.ready.len());
                let peak = out.iter().fold(0.0f32, |peak, x| peak.max(x.abs()));
                assert!(peak < 1.02, "{peak}");
                // Nothing of the voice cancels itself out.
                quiet += usize::from(step > 220 + held && peak < 0.97);
                hands.push(stream.in_hand());
            }
            assert_eq!(quiet, 0);
            let after = 200 + held as usize;
            assert!(hands[after + 4] > 8000, "{}", hands[after + 4]);
            assert!(hands[after + 4] < BEHIND + MOST, "{}", hands[after + 4]);
            assert!(hands[after + 370] < 8000, "{}", hands[after + 370]);
        }
    }

    #[test]
    fn what_is_missing_is_made_up_and_then_given_up() {
        let mut stream = Stream::new();
        let mut decoded = 0;
        for step in 0..100u32 {
            if step % 2 == 0 && step < 40 && step != 20 {
                stream.push(step / 2, piece(step / 2), true, false);
            }
            let mut out = [0.0; 512];
            let pressed = stream.play(&mut out);
            decoded += usize::from(out.iter().any(|x| *x != 0.0));
            if step > 70 {
                assert!(!pressed && out.iter().all(|x| *x == 0.0));
            }
        }
        assert!((36..44).contains(&decoded), "{decoded}");
        // So does beginning anew, and what comes too late is left out.
        for number in 0..4 {
            stream.push(number, piece(number), false, false);
        }
        let mut out = [0.0; 512];
        stream.play(&mut out);
        assert!(out[511] > 0.9);
    }
}
