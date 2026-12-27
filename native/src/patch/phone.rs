//! The pause menu on the phone. Only the host can save and load a co-op game,
//! so the guest's buttons for it are off. They would start a game of their own.

use super::{Edit, menu, player, radio, restore::retry, story};
use crate::{Ptr, Text, session};
use std::sync::atomic::{AtomicUsize, Ordering};

static COMMAND: AtomicUsize = AtomicUsize::new(0);
static LOAD: AtomicUsize = AtomicUsize::new(0);
static THINK: AtomicUsize = AtomicUsize::new(0);

// The phone whose buttons are off already.
static DONE: AtomicUsize = AtomicUsize::new(0);

pub(super) const EDITS: &[Edit] = &[
    // CINFRAPhoneScreen
    Edit::hook(
        0x004F_178C,
        0x001D_D020,
        || command as *const () as usize,
        &COMMAND,
    ),
    Edit::hook(
        0x004F_1958,
        0x003C_25F0,
        || load as *const () as usize,
        &LOAD,
    ),
    Edit::hook(
        0x004F_17A0,
        0x001D_E3C0,
        || think as *const () as usize,
        &THINK,
    ),
];

fn needs_host(command: &str) -> bool {
    let mut words = command.split_whitespace();
    match words.next() {
        Some("load" | "save" | "reload") => true,
        Some("switchscreen") => words.next().is_some_and(|page| {
            page.ends_with("_load_game.res") || page.ends_with("_save_game.res")
        }),
        _ => false,
    }
}

const LAST_SAVE: &str = "reload";
const SKIP_INTRO: &str = "engine ent_fire player_leaves trigger";

unsafe extern "thiscall" fn command(this: Ptr, command: Text) {
    let asked = unsafe { menu::text(command) };
    if needs_host(&asked) && retry::is_guest() {
        return;
    }
    let original: menu::OnCommand = unsafe { std::mem::transmute(COMMAND.load(Ordering::Acquire)) };
    if asked.trim().eq_ignore_ascii_case(SKIP_INTRO) && session::coop_active() {
        story::skip_intro();
        return unsafe { original(this, c"engine gameui_hide".as_ptr()) };
    }
    if asked.trim().eq_ignore_ascii_case(LAST_SAVE) && session::coop_active() {
        player::queue(c"mp_load\n");
        return unsafe { original(this, c"engine gameui_hide".as_ptr()) };
    }
    unsafe { original(this, command) };
}

unsafe extern "thiscall" fn load(this: Ptr, file: Text, path: Text, keys: Ptr, when: Ptr) {
    DONE.store(0, Ordering::Release);
    let original: menu::LoadSettings = unsafe { std::mem::transmute(LOAD.load(Ordering::Acquire)) };
    unsafe { radio::screen::load_settings(original, this, file, path, keys, when) };
}

unsafe extern "thiscall" fn think(this: Ptr) {
    let original: menu::Think = unsafe { std::mem::transmute(THINK.load(Ordering::Acquire)) };
    unsafe { original(this) };
    if DONE.load(Ordering::Acquire) != this as usize && retry::is_guest() {
        DONE.store(this as usize, Ordering::Release);
        for button in [
            c"reload_button",
            c"load_button",
            c"save_button",
            c"skip_intro_button",
        ] {
            unsafe { menu::enable(this, button, false) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_saving_and_loading_need_the_host() {
        for command in [
            "reload",
            "load slot_1",
            "save slot_2",
            "switchscreen scripts/screens/infra_phone_load_game.res",
            "switchscreen scripts/screens/infra_phone_save_game.res",
        ] {
            assert!(needs_host(command));
        }
        for command in [
            "menu",
            "quit",
            "engine gameui_hide",
            "switchscreen scripts/screens/infra_phone.res",
            "switchscreen scripts/screens/infra_phone_options.res",
        ] {
            assert!(!needs_host(command));
        }
    }
}
