//! What the games tell each other about voices. It travels in the messages that
//! the engine has for its own voice chat, which nothing else uses in co-op.

use super::super::badge::Card;
use super::super::outfit::Outfit;
use super::super::player::PLAYERS;
use crate::talk::stage::{Radio, Signal};
use crate::talk::stream::Piece;

// What the engine's own chat sends never begins like this.
const MARK: [u8; 2] = [0xC0, 0x0B];
const VOICE: u8 = 1;
const PEOPLE: u8 = 2;
const ME: u8 = 3;
const CARD: u8 = 4;
const GO: u8 = 5;
const FETCH: u8 = 6;
const OUTFIT: u8 = 7;
// The longest name that Steam has.
const NAME: usize = 128;
// The most that fits into one of the engine's messages.
pub(super) const MOST: usize = 4096;

/// A voice as it travels.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Sound {
    // Packed by our own coder, so many frames.
    Own(u8, Vec<u8>),
    // Packed by Steam.
    Steam(Vec<u8>),
    // Nothing, only the end of what was said before.
    End,
}

/// Somebody as the host sees them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Someone {
    pub eyes: [f32; 3],
    // Up and down, and around.
    pub angles: [f32; 2],
    pub radio: Radio,
    // The button of the radio is down.
    pub pressed: bool,
    // They look at something from somewhere else, such as a scene.
    pub away: bool,
    pub signal: Signal,
    pub who: Who,
}

/// Who somebody is where the room is, and whether they are in the voice room
/// that Epic has for it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Who {
    pub id: u64,
    pub epic: bool,
}

pub(super) type People = [Option<Someone>; PLAYERS];

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Message {
    // From whoever speaks, by way of the host.
    Voice {
        number: u32,
        sound: Sound,
        pressed: bool,
        last: bool,
    },
    // From the host to everybody.
    People(People),
    // From everybody to the host.
    Me(Who),
    // From everybody to everybody, by way of the host.
    Card(Card),
    Go(u8),
    Fetch(u8),
    Outfit(Outfit),
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (now, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*now)
    }

    fn number(&mut self) -> Option<f32> {
        self.take()
            .map(f32::from_le_bytes)
            .filter(|x| x.is_finite())
    }
}

// Whether a message of the engine's voice chat is one of these.
pub(super) fn is_ours(data: &[u8]) -> bool {
    data.starts_with(&MARK)
}

pub(super) fn is_voice(data: &[u8]) -> bool {
    is_ours(data) && data.get(2) == Some(&VOICE)
}

impl Message {
    pub fn pack(&self) -> Vec<u8> {
        let mut out = MARK.to_vec();
        match self {
            Self::Voice {
                number,
                sound,
                pressed,
                last,
            } => {
                let (kind, data): (u8, &[u8]) = match sound {
                    Sound::End => (0, &[]),
                    Sound::Steam(data) => (1, data),
                    Sound::Own(frames, data) => (2 + frames, data),
                };
                out.extend([VOICE, u8::from(*pressed) | u8::from(*last) << 1, kind]);
                out.extend(number.to_le_bytes());
                out.extend(data);
            }
            Self::People(people) => {
                out.push(PEOPLE);
                for one in people {
                    let Some(one) = one else {
                        out.push(0);
                        continue;
                    };
                    let radio = match one.radio {
                        Radio::None => 0,
                        Radio::Pocket => 1,
                        Radio::Right => 2,
                        Radio::Left => 3,
                    };
                    let flags = u8::from(one.pressed) << 3
                        | u8::from(one.away) << 4
                        | u8::from(one.who.epic) << 5
                        | (one.signal as u8) << 6;
                    out.push(1 | radio << 1 | flags);
                    for x in one.eyes.iter().chain(&one.angles) {
                        out.extend(x.to_le_bytes());
                    }
                    out.extend(one.who.id.to_le_bytes());
                }
            }
            Self::Me(who) => {
                out.extend([ME, u8::from(who.epic)]);
                out.extend(who.id.to_le_bytes());
            }
            Self::Go(slot) => out.extend([GO, *slot]),
            Self::Fetch(slot) => out.extend([FETCH, *slot]),
            Self::Outfit(one) => out.extend([OUTFIT, one.character, one.hat]),
            Self::Card(card) => {
                out.push(CARD);
                out.extend(card.steam.to_le_bytes());
                out.extend(&card.name.as_bytes()[..card.name.floor_char_boundary(NAME)]);
            }
        }
        out
    }

    pub fn unpack(data: &[u8]) -> Option<Self> {
        let mut reader = Reader(data.strip_prefix(&MARK)?);
        match reader.take()? {
            [VOICE] => {
                let [flags, kind] = reader.take()?;
                let number = u32::from_le_bytes(reader.take()?);
                let rest = reader.0.to_vec();
                Some(Self::Voice {
                    number,
                    sound: match kind {
                        0 => Sound::End,
                        1 => Sound::Steam(rest),
                        // More would be longer than anybody sends at once.
                        3..=10 => Sound::Own(kind - 2, rest),
                        _ => return None,
                    },
                    pressed: flags & 1 != 0,
                    last: flags & 2 != 0,
                })
            }
            [PEOPLE] => {
                let mut people = People::default();
                for one in &mut people {
                    let [flags] = reader.take()?;
                    if flags & 1 == 0 {
                        continue;
                    }
                    *one = Some(Someone {
                        eyes: [reader.number()?, reader.number()?, reader.number()?],
                        angles: [reader.number()?, reader.number()?],
                        radio: match flags >> 1 & 3 {
                            0 => Radio::None,
                            1 => Radio::Pocket,
                            2 => Radio::Right,
                            _ => Radio::Left,
                        },
                        pressed: flags & 8 != 0,
                        away: flags & 16 != 0,
                        signal: Signal::ALL[usize::from(flags >> 6)],
                        who: Who {
                            id: u64::from_le_bytes(reader.take()?),
                            epic: flags & 32 != 0,
                        },
                    });
                }
                Some(Self::People(people))
            }
            [ME] => {
                let [epic] = reader.take()?;
                Some(Self::Me(Who {
                    id: u64::from_le_bytes(reader.take()?),
                    epic: epic != 0,
                }))
            }
            [GO] => {
                let [slot] = reader.take()?;
                Some(Self::Go(slot))
            }
            [FETCH] => {
                let [slot] = reader.take()?;
                Some(Self::Fetch(slot))
            }
            [OUTFIT] => {
                let [character, hat] = reader.take()?;
                Some(Self::Outfit(Outfit { character, hat }))
            }
            [CARD] => {
                let steam = u64::from_le_bytes(reader.take()?);
                let name = std::str::from_utf8(reader.0).ok()?;
                (name.len() <= NAME).then(|| {
                    Self::Card(Card {
                        steam,
                        name: name.to_owned(),
                    })
                })
            }
            _ => None,
        }
    }
}

impl Sound {
    // A piece as it travels, if it does not have to be packed first.
    pub fn from(piece: Piece) -> Self {
        match piece {
            Piece::Packed(data, frames) if data.len() + 16 < MOST => Self::Own(frames as u8, data),
            _ => Self::End,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_arrive_as_they_were_sent() {
        let someone = Someone {
            eyes: [-3000.5, 12.0, 700.25],
            angles: [-12.5, 170.0],
            radio: Radio::Left,
            pressed: true,
            away: false,
            signal: Signal::Barely,
            who: Who {
                id: 0x0110_0001_1234_5678,
                epic: true,
            },
        };
        let other = Someone {
            radio: Radio::Pocket,
            away: true,
            signal: Signal::Light,
            ..Someone::default()
        };
        let voice = |sound, pressed, last| Message::Voice {
            number: 70_000,
            sound,
            pressed,
            last,
        };
        for message in [
            voice(Sound::Own(2, vec![1, 2, 3]), true, false),
            voice(Sound::Steam(vec![9; 900]), false, false),
            voice(Sound::End, false, true),
            Message::People([Some(someone), None, Some(other), None]),
            Message::Me(Who { id: 7, epic: true }),
            Message::Go(2),
            Message::Fetch(3),
            Message::Outfit(Outfit {
                character: 4,
                hat: 9,
            }),
            Message::Card(Card {
                steam: 0x0110_0001_1234_5678,
                name: "Märk \u{1F527}".into(),
            }),
        ] {
            let data = message.pack();
            assert!(is_ours(&data) && data.len() < MOST);
            assert_eq!(is_voice(&data), matches!(message, Message::Voice { .. }));
            assert_eq!(Message::unpack(&data), Some(message));
        }
    }

    #[test]
    fn rubbish_is_not_a_message() {
        let whole = Message::People([Some(Someone::default()); PLAYERS]).pack();
        for length in 0..whole.len() {
            assert_eq!(Message::unpack(&whole[..length]), None);
        }
        let mut wrong = whole.clone();
        wrong[4..8].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(Message::unpack(&wrong), None);
        assert_eq!(Message::unpack(b"something else"), None);
        assert_eq!(
            Message::unpack(&[MARK[0], MARK[1], VOICE, 0, 60, 0, 0, 0, 0]),
            None
        );
    }
}
