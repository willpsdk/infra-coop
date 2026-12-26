use super::held;
use super::player::{self, HOST, PLAYERS};
use super::reading::Variant;
use crate::talk::stage::Signal;
use crate::{Ptr, Text, command::method, console::log, session};
use std::ffi::CStr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CLASS: &str = "infra_coop_radio_signal";
const ACCEPT_INPUT: usize = 0xA0 / 4;
const INTEGER: u32 = 5;
const NOBODY: u32 = u32::MAX;
const TOUCHING: Duration = Duration::from_millis(300);

type Input = unsafe extern "thiscall" fn(Ptr, Text, Ptr, Ptr, Variant, i32) -> bool;

#[derive(Clone, Debug, Default, PartialEq)]
struct Zone {
    trigger: String,
    signal: Signal,
    phone: String,
    touched: [Option<Instant>; PLAYERS],
}

impl Zone {
    fn has(&self, who: usize, now: Instant) -> bool {
        self.touched[who].is_some_and(|last| now.duration_since(last) < TOUCHING)
    }
}

#[derive(Default)]
struct Signals {
    zones: Vec<Zone>,
    said: [Signal; PLAYERS],
    phones: Vec<(String, Signal)>,
}

static SIGNALS: Mutex<Option<Signals>> = Mutex::new(None);

fn strength(value: &str) -> Signal {
    let number = value.trim().parse::<usize>().unwrap_or(1).clamp(1, 4);
    Signal::ALL[number - 1]
}

fn bars(signal: Signal) -> u32 {
    [5, 3, 2, 1][signal as usize]
}

fn parse(entities: &str) -> Vec<Zone> {
    let mut zones = Vec::new();
    let (mut ours, mut zone) = (false, Zone::default());
    for line in entities.lines() {
        let mut quoted = line.split('"');
        match (line.trim(), quoted.nth(1), quoted.nth(1)) {
            ("{", ..) => (ours, zone) = (false, Zone::default()),
            ("}", ..) if ours && !zone.trigger.is_empty() => zones.push(std::mem::take(&mut zone)),
            (_, Some("classname"), Some(class)) => ours = class == CLASS,
            (_, Some("trigger"), Some(name)) => zone.trigger = name.to_owned(),
            (_, Some("strength"), Some(value)) => zone.signal = strength(value),
            (_, Some("phone"), Some(name)) => zone.phone = name.to_owned(),
            _ => {}
        }
    }
    zones
}

pub(super) fn begin(entities: &str) {
    let zones = parse(entities);
    if !zones.is_empty() {
        log(&format!(
            "signal: {} radio signal(s) in this map",
            zones.len()
        ));
    }
    if let Ok(mut signals) = SIGNALS.lock() {
        *signals = (!zones.is_empty()).then(|| Signals {
            zones,
            ..Signals::default()
        });
    }
}

pub(super) unsafe fn touch(trigger: Ptr, entity: Ptr) {
    let Ok(mut signals) = SIGNALS.lock() else {
        return;
    };
    let Some(signals) = signals.as_mut() else {
        return;
    };
    let slot = unsafe { player::slot_of_entity(entity) };
    if slot == 0 {
        return;
    }
    let name = unsafe { player::name(trigger) }.to_bytes();
    let now = Instant::now();
    for zone in &mut signals.zones {
        if name.eq_ignore_ascii_case(zone.trigger.as_bytes()) {
            zone.touched[slot - HOST] = Some(now);
        }
    }
}

fn worst(zones: &[Zone], who: usize, now: Instant) -> Signal {
    let zones = zones.iter().filter(|zone| zone.has(who, now));
    zones.map(|zone| zone.signal).max().unwrap_or_default()
}

fn phones(zones: &[Zone], now: Instant) -> Vec<(String, Signal)> {
    let mut phones: Vec<(String, Signal)> = Vec::new();
    for zone in zones.iter().filter(|zone| !zone.phone.is_empty()) {
        let used = (0..PLAYERS).any(|who| zone.has(who, now));
        let signal = if used { zone.signal } else { Signal::Clear };
        match phones.iter_mut().find(|(name, _)| *name == zone.phone) {
            Some((_, known)) => *known = signal.max(*known),
            None => phones.push((zone.phone.clone(), signal)),
        }
    }
    phones
}

pub(super) fn of(slot: usize) -> Signal {
    SIGNALS
        .lock()
        .ok()
        .and_then(|signals| signals.as_ref()?.said.get(slot.checked_sub(HOST)?).copied())
        .unwrap_or_default()
}

pub(super) unsafe fn frame() {
    let mut changed = Vec::new();
    {
        let Ok(mut signals) = SIGNALS.lock() else {
            return;
        };
        let Some(signals) = signals.as_mut().filter(|_| session::coop_active()) else {
            return;
        };
        let now = Instant::now();
        for who in 0..PLAYERS {
            let signal = worst(&signals.zones, who, now);
            if signals.said[who] != signal {
                signals.said[who] = signal;
                let number = signal as usize + 1;
                log(&format!("signal: player {} has {number}", who + HOST));
            }
        }
        let phones = phones(&signals.zones, now);
        for (name, signal) in &phones {
            let before = signals.phones.iter().find(|(known, _)| known == name);
            if before.map_or(Signal::Clear, |known| known.1) != *signal {
                changed.push((name.clone(), *signal));
            }
        }
        signals.phones = phones;
    }
    for (name, signal) in changed {
        unsafe { set_bars(&name, signal) };
    }
}

unsafe fn set_bars(name: &str, signal: Signal) {
    let Some(base) = player::server() else { return };
    for phone in unsafe { held::entities(base) } {
        let known = unsafe { player::name(phone) }.to_bytes();
        if known.eq_ignore_ascii_case(name.as_bytes()) {
            let input: Input = unsafe { std::mem::transmute(method(phone, ACCEPT_INPUT)) };
            let value = Variant([bars(signal), 0, 0, NOBODY, INTEGER]);
            let set: &CStr = c"SetBars";
            unsafe { input(phone, set.as_ptr(), phone, phone, value, 0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "{\n\"classname\" \"info_player_start\"\n\"origin\" \"9 9 9\"\n}\n\
        {\n\"trigger\" \"tunnel\"\n\"strength\" \"3\"\n\"phone\" \"bars\"\n\
        \"classname\" \"infra_coop_radio_signal\"\n}\n\
        {\n\"classname\" \"infra_coop_radio_signal\"\n\"trigger\" \"hole\"\n\"strength\" \"4\"\n}\n\
        {\n\"classname\" \"infra_coop_radio_signal\"\n\"strength\" \"4\"\n}\n\
        {\n\"classname\" \"trigger_multiple\"\n\"trigger\" \"hole\"\n}\n";

    #[test]
    fn a_map_says_where_the_signal_is_bad() {
        let zones = parse(MAP);
        assert_eq!(zones.len(), 2);
        assert_eq!(
            (zones[0].trigger.as_str(), zones[0].phone.as_str()),
            ("tunnel", "bars")
        );
        assert_eq!(
            (zones[0].signal, zones[1].signal),
            (Signal::Weak, Signal::Barely)
        );
        assert_eq!(strength("9"), Signal::Barely);
        assert_eq!(strength("rubbish"), Signal::Clear);
    }

    #[test]
    fn the_worst_counts_and_only_for_who_is_there() {
        let mut zones = parse(MAP);
        let now = Instant::now();
        zones[0].touched = [Some(now), Some(now), None, None];
        zones[1].touched[1] = Some(now);
        let signals = [0, 1, 2].map(|who| worst(&zones, who, now));
        assert_eq!(signals, [Signal::Weak, Signal::Barely, Signal::Clear]);
        assert_eq!(phones(&zones, now), [("bars".to_owned(), Signal::Weak)]);
        let later = now + TOUCHING;
        assert_eq!(worst(&zones, 1, later), Signal::Clear);
        assert_eq!(phones(&zones, later), [("bars".to_owned(), Signal::Clear)]);
    }
}
