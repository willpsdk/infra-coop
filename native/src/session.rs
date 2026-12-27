use crate::patch::player::PLAYERS;
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Instant;

pub struct Session {
    pub map: String,
    pub capacity: i32,
    pub paused: bool,
    started: Instant,
    seq: u64,
    frame_logged: bool,
    last_simulating: Option<bool>,
    // Opaque edict identities, never dereferenced or carried across maps.
    players: BTreeSet<usize>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            map: String::new(),
            capacity: 0,
            paused: false,
            started: Instant::now(),
            seq: 0,
            frame_logged: false,
            last_simulating: None,
            players: BTreeSet::new(),
        }
    }
}

pub static SESSION: Mutex<Option<Session>> = Mutex::new(None);

// Whether a game with this many places is a co-op one.
pub fn is_coop(places: i32) -> bool {
    (2..=PLAYERS as i32).contains(&places)
}

// This process hosts a co-op map.
pub fn coop_active() -> bool {
    SESSION.lock().is_ok_and(|session| {
        session
            .as_ref()
            .is_some_and(|s| is_coop(s.capacity) && !s.map.is_empty() && s.map != "main_menu")
    })
}

pub fn story_active() -> bool {
    SESSION.lock().is_ok_and(|session| {
        session
            .as_ref()
            .is_some_and(|s| s.capacity == 1 && !s.map.is_empty() && s.map != "main_menu")
    })
}

pub fn has_map() -> bool {
    SESSION.lock().is_ok_and(|session| {
        session
            .as_ref()
            .is_some_and(|s| !s.map.is_empty() && s.map != "pending")
    })
}

pub fn has_player(id: usize) -> bool {
    SESSION.lock().is_ok_and(|session| {
        session
            .as_ref()
            .is_some_and(|s| id != 0 && s.players.contains(&id))
    })
}

impl Session {
    pub fn stamp(&mut self, event: &str) -> String {
        self.seq += 1;
        let pid = std::process::id();
        let ms = self.started.elapsed().as_millis();
        format!("pid={pid} t={ms}ms #{} {event}", self.seq)
    }

    pub fn level(&mut self, map: String) {
        self.map = map;
        self.capacity = 0;
        self.players.clear();
        self.reset_frame_probe();
    }

    pub fn reset_frame_probe(&mut self) {
        self.frame_logged = false;
        self.last_simulating = None;
    }

    pub fn note_frame(&mut self, simulating: bool) -> Option<String> {
        if !self.frame_logged || self.last_simulating != Some(simulating) {
            self.frame_logged = true;
            self.last_simulating = Some(simulating);
            return Some(self.stamp(&format!(
                "game_frame simulating={simulating} {}",
                self.status()
            )));
        }
        None
    }

    pub fn player(&mut self, id: usize, joined: bool) -> bool {
        if self.paused || id == 0 {
            return false;
        }
        if joined {
            self.players.insert(id)
        } else {
            self.players.remove(&id)
        }
    }

    pub fn status(&self) -> String {
        let map = if self.map.is_empty() {
            "pending"
        } else {
            &self.map
        };
        format!(
            "map={map} players={}/{} paused={}",
            self.players.len(),
            self.capacity,
            self.paused
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_and_level_transition() {
        let mut s = Session::default();
        s.level("reserve".into());
        s.capacity = 4;
        assert!(s.player(1, true));
        assert!(!s.player(1, true));
        assert!(s.player(2, true));
        assert!(s.player(2, false));
        assert!(s.player(2, true));
        assert!(s.status().contains("players=2/4"));
        s.level("tunnel".into());
        assert!(s.status().contains("map=tunnel players=0/0"));
    }

    #[test]
    fn frame_probe_logs_transitions_only() {
        let mut s = Session::default();
        assert!(s.note_frame(false).is_some());
        assert!(s.note_frame(false).is_none());
        assert!(s.note_frame(true).is_some());
        assert!(s.note_frame(true).is_none());
        s.reset_frame_probe();
        assert!(s.note_frame(true).is_some());
    }
}
