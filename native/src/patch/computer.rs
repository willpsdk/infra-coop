//! Buttons on the screens in the map, such as the Exit of a computer. The game
//! runs their relays with a console command that needs cheats in co-op, so they
//! did nothing and nobody could leave a computer. The server does it for them.

use super::{Edit, held, menu, player, reading, restore::retry, team};
use crate::{Ptr, Text, console::log, session};
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};

// What a screen sends. The engine sends commands it does not know to the server.
pub(crate) const COMMAND: &CStr = c"coop_screen_button";

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

// CINFRAScreenPanel's OnCommand, client.dll 6905.
pub(super) const EDITS: &[Edit] = &[Edit::hook(
    0x004F_20FC,
    0x001D_DFC0,
    || command as *const () as usize,
    &ORIGINAL,
)];

fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 128
        && name
            .bytes()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == b'_')
}

// The relay a button runs.
fn relay(command: &str) -> Option<&str> {
    let words: Vec<_> = command.split_whitespace().collect();
    let [engine, fire, name, input] = words[..] else {
        return None;
    };
    (engine.eq_ignore_ascii_case("engine")
        && fire.eq_ignore_ascii_case("ent_fire")
        && input.eq_ignore_ascii_case("trigger")
        && is_name(name))
    .then_some(name)
}

unsafe extern "thiscall" fn command(this: Ptr, command: Text) {
    let original: menu::OnCommand =
        unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    let asked = unsafe { menu::text(command) };
    if let Some(name) = relay(&asked)
        && (session::coop_active() || retry::is_guest())
        && let Ok(ours) = CString::new(format!("engine {} {name}", COMMAND.to_string_lossy()))
    {
        return unsafe { original(this, ours.as_ptr()) };
    }
    unsafe { original(this, command) };
}

fn nearest(from: &player::Vector, places: &[player::Vector]) -> Option<usize> {
    (0..places.len()).min_by(|&a, &b| {
        team::distance(from, &places[a]).total_cmp(&team::distance(from, &places[b]))
    })
}

// Someone pressed a button. Two computers can share a name for their relays,
// and then only the one in front of them is meant.
pub(crate) unsafe fn press(slot: usize, name: &str) {
    let (Some(base), Some(player)) = (player::server(), unsafe { player::in_slot(slot) }) else {
        return;
    };
    if !is_name(name) || !unsafe { player::alive(player) } {
        return;
    }
    let relays: Vec<_> = unsafe { held::entities(base) }
        .into_iter()
        .filter(|&entity| {
            unsafe { player::name(entity) }
                .to_bytes()
                .eq_ignore_ascii_case(name.as_bytes())
        })
        .collect();
    let places: Vec<_> = relays
        .iter()
        .map(|&relay| unsafe { player::origin(relay) })
        .collect();
    if let Some(index) = nearest(&unsafe { player::origin(player) }, &places) {
        unsafe { reading::tell(relays[index], c"Trigger", player) };
        log(&format!("screen: player {slot} runs {name}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_names_its_relay() {
        assert_eq!(
            relay("engine ent_fire computer_disable_viewcontrol trigger"),
            Some("computer_disable_viewcontrol")
        );
        assert_eq!(relay("Engine Ent_Fire relay_1 Trigger "), Some("relay_1"));
    }

    #[test]
    fn everything_else_stays_as_it_is() {
        for other in [
            "",
            "engine gameui_hide",
            "switchscreen a.res",
            "engine ent_fire relay kill",
            "engine ent_fire relay trigger 1",
            "engine ent_fire relay;quit trigger",
            "engine ent_fire !player trigger",
        ] {
            assert_eq!(relay(other), None, "{other}");
        }
    }

    #[test]
    fn the_computer_in_front_is_meant() {
        // The water plant's two computers, one above the other.
        let relays = [[4592.7, 2947.4, -2024.0], [4464.6, 2944.1, -1904.0]];
        assert_eq!(nearest(&[4562.0, 2980.0, -2110.0], &relays), Some(0));
        assert_eq!(nearest(&[4470.0, 2960.0, -1984.0], &relays), Some(1));
        assert_eq!(nearest(&[0.0; 3], &[]), None);
    }
}
