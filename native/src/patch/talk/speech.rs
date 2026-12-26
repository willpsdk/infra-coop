//! What this player says, and how it gets to the others. In a room on Steam,
//! Steam itself records and packs it. In one on Epic it goes into Epic's voice
//! room. And where neither can be had, or the player chose a microphone that
//! Steam knows nothing about, it is packed here and goes through the game.

use super::choice::{self, Choice};
use super::message::{Message, Sound};
use crate::talk::crew::{self, Crew};
use crate::talk::stage::lock;
use crate::talk::stream::Piece;
use crate::{online, steam};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

// Steam says nothing at all while nobody speaks.
const PAUSE: Duration = Duration::from_millis(160);
// It takes a moment to begin, but not longer than this.
const PATIENCE: Duration = Duration::from_secs(3);
const NEXT_TRY: Duration = Duration::from_secs(120);
// How late one's own voice comes back from Steam, in samples.
const BEHIND: u32 = 6000;

/// What there is to pass on after a frame.
pub(super) enum News {
    // To the host, for everybody.
    Tell(Vec<u8>),
    // Into Epic's voice room.
    Say(Vec<f32>),
}

/// Who listens to the microphone.
#[derive(Clone, Debug, PartialEq)]
enum Ear {
    Nobody,
    Steam,
    // This mod, on the microphone with this id.
    Own(String),
}

#[derive(Default)]
struct Steam {
    recording: bool,
    heard: Option<Instant>,
    // Since when it does not work, and when that was final.
    refusing: Option<Instant>,
    refused: Option<Instant>,
}

pub(super) struct Speech {
    // The number of the last piece that was sent.
    number: u32,
    ear: Ear,
    // Whether everybody is in Epic's voice room.
    epic: bool,
    steam: Steam,
}

// Numbers go up even from one game to the next, so that nothing new is ever
// taken for something old.
pub(super) fn first_number() -> u32 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |now| (now.as_millis() / 16) as u32)
}

fn ear(choice: Choice, steam: bool) -> Ear {
    match choice {
        Choice::Off => Ear::Nobody,
        Choice::This(one) => Ear::Own(one.id),
        Choice::Usual if steam => Ear::Steam,
        Choice::Usual => Ear::Own(String::new()),
    }
}

impl Speech {
    pub fn new() -> Self {
        Self {
            number: first_number(),
            ear: Ear::Nobody,
            epic: false,
            steam: Steam::default(),
        }
    }

    // Nobody is there to hear anything.
    pub fn rest(&mut self) {
        self.ear = Ear::Nobody;
        self.steam.record(false);
    }

    // Somebody is, and `epic` says whether all of them through Epic's room.
    // Returns the microphone to listen to, and whether its sound stays as it is.
    pub fn listen(&mut self, epic: bool) -> (Option<String>, bool) {
        let steam = &self.steam;
        let steam = !online::epic()
            && !crew::is_silent()
            && !crew::has_stand_in()
            && steam.refused.is_none_or(|at| at.elapsed() > NEXT_TRY);
        self.ear = ear(choice::now(), steam);
        self.epic = epic;
        self.steam.record(self.ear == Ear::Steam);
        match &self.ear {
            Ear::Own(id) => (Some(id.clone()), epic),
            _ => (None, false),
        }
    }

    fn message(&mut self, sound: Sound, pressed: bool, last: bool) -> News {
        self.number = self.number.wrapping_add(1);
        let message = Message::Voice {
            number: self.number,
            sound,
            pressed,
            last,
        };
        News::Tell(message.pack())
    }

    // What was said since the last frame. After a longer pause it is old.
    pub fn said(&mut self, crew: &Crew, pressed: bool, stalled: bool) -> Vec<News> {
        let mut news = Vec::new();
        for one in crew.said() {
            match one.piece {
                _ if stalled => {}
                // Before the button and after it, everything counts as said.
                Piece::Samples(samples) if self.epic => news.push(News::Say(samples)),
                piece => news.push(self.message(Sound::from(piece), one.pressed, one.last)),
            }
        }
        if self.ear != Ear::Steam {
            return news;
        }
        match self.steam.hear() {
            Some(data) if !stalled => {
                if let Some(own) = steam::unpack_voice(&data) {
                    let shared = crew.shared();
                    shared.behind.store(BEHIND, Ordering::Relaxed);
                    lock(&shared.own).extend(own);
                }
                news.push(self.message(Sound::Steam(data), pressed, false));
            }
            Some(_) => {}
            None => {
                if self.steam.heard.is_some_and(|at| at.elapsed() > PAUSE) {
                    self.steam.heard = None;
                    news.push(self.message(Sound::End, pressed, true));
                }
            }
        }
        news
    }
}

impl Steam {
    fn record(&mut self, on: bool) {
        if self.recording != on {
            self.recording = on;
            self.heard = None;
            self.refusing = None;
            steam::record_voice(on);
        }
    }

    fn hear(&mut self) -> Option<Vec<u8>> {
        match steam::voice() {
            steam::Voice::Packed(data) => {
                self.heard = Some(Instant::now());
                self.refusing = None;
                self.refused = None;
                Some(data)
            }
            steam::Voice::Nothing => {
                self.refusing = None;
                None
            }
            steam::Voice::Refused => {
                let since = *self.refusing.get_or_insert_with(Instant::now);
                if since.elapsed() > PATIENCE {
                    self.refused = Some(Instant::now());
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::sound::Microphone;

    #[test]
    fn steam_listens_unless_the_player_chose_a_microphone() {
        let one = Choice::This(Microphone {
            id: "id".into(),
            name: "name".into(),
        });
        assert_eq!(ear(Choice::Usual, true), Ear::Steam);
        assert_eq!(ear(Choice::Usual, false), Ear::Own(String::new()));
        assert_eq!(ear(one.clone(), true), Ear::Own("id".into()));
        assert_eq!(ear(one, false), Ear::Own("id".into()));
        assert_eq!(ear(Choice::Off, true), Ear::Nobody);
    }

    #[test]
    fn pieces_are_numbered_one_after_the_other() {
        let mut speech = Speech::new();
        let mut number = || match speech.message(Sound::End, false, true) {
            News::Tell(data) => match Message::unpack(&data) {
                Some(Message::Voice { number, .. }) => number,
                other => panic!("{other:?}"),
            },
            News::Say(_) => panic!("samples"),
        };
        let first = number();
        assert_eq!(number(), first + 1);
        assert!(first > 1_000_000);
    }
}
