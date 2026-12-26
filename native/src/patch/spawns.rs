//! `info_player_start_1` to `info_player_start_4`: a map's own place for each
//! player. The game knows none of them, so they are read from the map file.

use super::{button, signal};
use crate::console::log;
use crate::patch::player::Vector;
use crate::patch::player::{HOST, PLAYERS};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

// Position and angles.
pub(super) type Start = (Vector, Vector);

static STARTS: Mutex<[Option<Start>; PLAYERS]> = Mutex::new([None; PLAYERS]);

// The entity list is the first lump of a map.
// The folder of the co-op campaign, next to the game's own.
const CAMPAIGN: &str = "infra_coop_campain";
const HEADER: usize = 16;
const LARGEST: usize = 16 * 1024 * 1024;

fn entities(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut header = [0; HEADER];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"VBSP" {
        return None;
    }
    let number = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let (at, length) = (number(8), number(12) as usize);
    if length > LARGEST {
        return None;
    }
    let mut text = vec![0; length];
    file.seek(SeekFrom::Start(at.into())).ok()?;
    file.read_exact(&mut text).ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

fn vector(text: &str) -> Vector {
    let mut parts = text.split_whitespace().map(|p| p.parse().unwrap_or(0.0));
    std::array::from_fn(|_| parts.next().unwrap_or(0.0))
}

fn parse(entities: &str) -> [Option<Start>; PLAYERS] {
    let mut starts = [None; PLAYERS];
    let (mut slot, mut origin, mut angles) = (None, None, [0.0; 3]);
    for line in entities.lines() {
        let mut quoted = line.split('"');
        match (line.trim(), quoted.nth(1), quoted.nth(1)) {
            ("{", ..) => (slot, origin, angles) = (None, None, [0.0; 3]),
            ("}", ..) => {
                if let (Some(slot), Some(origin)) = (slot, origin) {
                    starts[slot] = Some((origin, angles));
                }
            }
            (_, Some("classname"), Some(class)) => {
                slot = class
                    .strip_prefix("info_player_start_")
                    .and_then(|number| number.parse::<usize>().ok()?.checked_sub(HOST))
                    .filter(|&slot| slot < PLAYERS);
            }
            (_, Some("origin"), Some(value)) => origin = Some(vector(value)),
            (_, Some("angles"), Some(value)) => angles = vector(value),
            _ => {}
        }
    }
    starts
}

pub(crate) fn begin(map: &str) {
    let found = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            // In the order the game itself looks.
            let game = exe.parent()?;
            ["infra", CAMPAIGN].iter().find_map(|folder| {
                entities(&game.join(folder).join("maps").join(format!("{map}.bsp")))
            })
        })
        .unwrap_or_default();
    signal::begin(&found);
    button::begin(&found);
    let found = parse(&found);
    let count = found.iter().flatten().count();
    if count > 0 {
        log(&format!("spawns: {count} co-op start(s) in this map"));
    }
    if let Ok(mut starts) = STARTS.lock() {
        *starts = found;
    }
}

// Where the map wants this player, if it says.
pub(super) fn of(slot: usize) -> Option<Start> {
    let starts = STARTS.lock().ok()?;
    starts.get(slot.checked_sub(HOST)?).copied().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_player_has_a_place_of_their_own() {
        let map = "{\n\"classname\" \"info_player_start\"\n\"origin\" \"9 9 9\"\n}\n\
                   {\n\"origin\" \"1 2 3\"\n\"angles\" \"0 90 0\"\n\
                   \"classname\" \"info_player_start_2\"\n}\n";
        assert_eq!(
            parse(map),
            [None, Some(([1.0, 2.0, 3.0], [0.0, 90.0, 0.0])), None, None]
        );
    }
}
