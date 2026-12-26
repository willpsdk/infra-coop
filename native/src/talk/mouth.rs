//! What somebody says: leaves out whatever is not a voice, and cuts the rest
//! into pieces for the others.

use super::clean::Cleaner;
use super::codec::{Encoder, FRAME};
use super::stream::Piece;
use std::collections::VecDeque;

const FRAMES: usize = 2;
const LENGTH: usize = FRAMES * FRAME;
// Pieces from just before somebody was noticed to speak.
const EARLIER: usize = 3;
// How much louder or quieter a voice may get from one sample to the next where it
// begins and ends in a stream that never does.
const FADE: f32 = 1.0 / 240.0;

/// A piece on its way to the others.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Said {
    pub piece: Piece,
    pub pressed: bool,
    pub last: bool,
}

pub(crate) struct Mouth {
    cleaner: Cleaner,
    encoder: Encoder,
    clean: Vec<f32>,
    before: VecDeque<Vec<f32>>,
    speaking: bool,
    // How many pieces ago somebody spoke, and how loud the steady stream is.
    since: usize,
    level: f32,
}

impl Mouth {
    pub fn new() -> Self {
        Self {
            cleaner: Cleaner::new(),
            encoder: Encoder::new(),
            clean: Vec::new(),
            before: VecDeque::new(),
            speaking: false,
            since: usize::MAX,
            level: 0.0,
        }
    }

    // `plain` pieces are samples, for whoever packs them in another way, and they
    // never stop. The clean voice also goes to `own`.
    pub fn hear(
        &mut self,
        samples: &[f32],
        pressed: bool,
        plain: bool,
        own: &mut VecDeque<f32>,
        said: &mut Vec<Said>,
    ) {
        let from = self.clean.len();
        self.cleaner.run(samples, &mut self.clean);
        // The radio sends whatever there is while its button is down.
        let speaks = self.cleaner.speaks() || pressed;
        if speaks {
            own.extend(&self.clean[from..]);
        }
        while self.clean.len() >= LENGTH {
            let part: Vec<f32> = self.clean.drain(..LENGTH).collect();
            self.since = if speaks {
                0
            } else {
                self.since.saturating_add(1)
            };
            if plain {
                said.extend(self.steadily(part, pressed));
                continue;
            }
            if !speaks && !self.speaking {
                self.before.push_back(part);
                if self.before.len() > EARLIER {
                    self.before.pop_front();
                }
                continue;
            }
            if !self.speaking {
                self.encoder = Encoder::new();
                for part in std::mem::take(&mut self.before) {
                    said.push(self.say(&part, false, false));
                }
            }
            self.speaking = speaks;
            said.push(self.say(&part, pressed, !speaks));
        }
    }

    fn say(&mut self, samples: &[f32], pressed: bool, last: bool) -> Said {
        Said {
            piece: Piece::Packed(self.encoder.pack(samples), FRAMES),
            pressed,
            last,
        }
    }

    // Somebody else's voice room goes by how much it was given for what time it
    // is, so it has to get silence too. Everything goes out a little later, for
    // the beginning of a word is only known to be one after it.
    fn steadily(&mut self, part: Vec<f32>, pressed: bool) -> Option<Said> {
        self.speaking = false;
        self.before.push_back(part);
        if self.before.len() <= EARLIER {
            return None;
        }
        let mut part = self.before.pop_front()?;
        let wanted = if self.since > EARLIER { 0.0 } else { 1.0 };
        for x in &mut part {
            self.level += (wanted - self.level).clamp(-FADE, FADE);
            *x *= self.level;
        }
        Some(Said {
            piece: Piece::Samples(part),
            pressed,
            last: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::dsp::{RATE, Random};
    use std::f32::consts::PI;

    #[test]
    fn only_a_voice_is_passed_on_with_its_beginning() {
        let mut random = Random::new(3);
        let mut mouth = Mouth::new();
        let mut own = VecDeque::new();
        let mut said = Vec::new();
        let mut counts = Vec::new();
        for i in 0..400 {
            let part: Vec<f32> = (0..480)
                .map(|k| {
                    let t = (i * 480 + k) as f32 / RATE as f32;
                    let voice = (2.0 * PI * 3.0 * t).sin().max(0.0) * (2.0 * PI * 300.0 * t).sin();
                    let loud = if (150..250).contains(&i) { 0.2 } else { 0.0 };
                    loud * voice + 0.001 * random.normal()[0]
                })
                .collect();
            mouth.hear(&part, false, false, &mut own, &mut said);
            counts.push(said.len());
        }
        assert_eq!(counts[149], 0);
        // The first word begins a sixth of a second in.
        assert!(counts[172] >= EARLIER, "{}", counts[172]);
        // A second of voice, what came before and what is kept after it.
        assert!((50..80).contains(&said.len()), "{}", said.len());
        assert_eq!(counts[330], counts[399]);
        assert!(said[..said.len() - 1].iter().all(|one| !one.last));
        assert!(said[said.len() - 1].last);
        assert!(own.len() > RATE && own.len() < 2 * RATE);
        // With the button down everything goes out.
        said.clear();
        mouth.hear(&vec![0.0; RATE], true, false, &mut own, &mut said);
        assert!(said.len() > 40 && said.iter().skip(EARLIER).all(|one| one.pressed));
        assert!(matches!(&said[9].piece, Piece::Packed(_, FRAMES)));
    }

    #[test]
    fn a_steady_stream_has_silence_between_the_words() {
        let mut random = Random::new(5);
        let mut mouth = Mouth::new();
        let mut own = VecDeque::new();
        let mut said = Vec::new();
        let voice = |k: usize| {
            let t = k as f32 / RATE as f32;
            // Two words of half a second, a second apart.
            let word = (RATE..RATE * 3 / 2).contains(&k) || (RATE * 5 / 2..RATE * 3).contains(&k);
            let speech = (2.0 * PI * 4.0 * t).sin().abs() * (2.0 * PI * 300.0 * t).sin();
            if word { 0.2 * speech } else { 0.0 }
        };
        for i in 0..400 {
            let part: Vec<f32> = (0..480)
                .map(|k| voice(i * 480 + k) + 0.001 * random.normal()[0])
                .collect();
            mouth.hear(&part, false, true, &mut own, &mut said);
        }
        let mut all = Vec::new();
        for one in &said {
            assert!(!one.last);
            let Piece::Samples(samples) = &one.piece else {
                panic!("packed");
            };
            all.extend_from_slice(samples);
        }
        // Nothing is missing but what is still on its way.
        let missing = 400 * 480 - all.len();
        assert!(missing <= (EARLIER + 1) * LENGTH + 2048, "{missing}");
        let loud = |from: f32, to: f32| {
            let part = &all[(from * RATE as f32) as usize..(to * RATE as f32) as usize];
            (part.iter().map(|x| x * x).sum::<f32>() / part.len() as f32).sqrt()
        };
        assert!(loud(0.2, 0.9) == 0.0 && loud(2.1, 2.4) == 0.0 && loud(3.6, 3.8) == 0.0);
        assert!(loud(1.1, 1.5) > 0.05 && loud(2.6, 3.0) > 0.05);
        // It neither begins nor ends with a jump.
        let jump = all.windows(2).map(|two| (two[1] - two[0]).abs());
        assert!(jump.fold(0.0, f32::max) < 0.02);
    }
}
