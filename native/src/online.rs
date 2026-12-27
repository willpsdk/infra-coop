use crate::console::log;
use crate::patch::player::PLAYERS;
use crate::{CStr, Ptr, epic, room, steam};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) type SteamId = u64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Call(pub(crate) u64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Refusal {
    Missing,
    SameAccount,
    Failed,
}

static EPIC: AtomicBool = AtomicBool::new(false);

pub(crate) fn epic() -> bool {
    EPIC.load(Ordering::Acquire)
}

pub(crate) fn available() -> bool {
    if epic() {
        epic::available()
    } else {
        steam::available()
    }
}

pub(crate) fn why_unavailable() -> &'static str {
    match (epic(), epic::signing_in()) {
        (false, _) => "Steam is offline. Go online in Steam, or all use mp_net_epic.",
        (true, true) => "Still signing in to Epic. Please try again in a moment.",
        (true, false) => "Epic could not sign you in. The console says why.",
    }
}

pub(crate) fn not_created() -> &'static str {
    if available() {
        "The room could not be created. Please try again."
    } else {
        why_unavailable()
    }
}

pub(crate) fn no_answer() -> &'static str {
    if epic() {
        "Epic did not answer. Please try again."
    } else {
        "Steam did not answer. Please try again."
    }
}

pub(crate) fn me() -> Option<SteamId> {
    if epic() { epic::my_id() } else { steam::me() }
}

pub(crate) fn name(who: SteamId) -> String {
    if epic() {
        epic::name(who)
    } else {
        steam::name(who)
    }
}

pub(crate) fn create_lobby(code: &str) -> Option<Call> {
    if epic() {
        epic::create_lobby(PLAYERS as u32, code)
    } else {
        steam::create_lobby(PLAYERS as i32)
    }
}

pub(crate) fn created(call: Call) -> Option<Result<SteamId, Refusal>> {
    if epic() {
        epic::entered(call)
    } else {
        steam::created(call).map(|answer| answer.map_err(|()| Refusal::Failed))
    }
}

pub(crate) fn leave_lobby(lobby: SteamId) {
    if epic() {
        epic::leave_lobby();
    } else {
        steam::leave_lobby(lobby);
    }
}

pub(crate) fn members(lobby: SteamId) -> Vec<SteamId> {
    if epic() {
        epic::members()
    } else {
        steam::members(lobby)
    }
}

pub(crate) fn owner(lobby: SteamId) -> Option<SteamId> {
    if epic() {
        epic::owner()
    } else {
        steam::owner(lobby)
    }
}

pub(crate) fn data(lobby: SteamId, key: &CStr) -> String {
    if epic() {
        epic::data(key)
    } else {
        steam::data(lobby, key)
    }
}

pub(crate) fn set_data(lobby: SteamId, key: &CStr, value: &str) {
    if epic() {
        epic::set_data(key, value);
    } else {
        steam::set_data(lobby, key, value);
    }
}

pub(crate) fn tick() {
    epic::tick();
}

fn choose(epic: bool) {
    if epic == self::epic() {
        return log(if epic {
            "network: already on Epic"
        } else {
            "network: already on Steam"
        });
    }
    if epic && let Err(why) = epic::start() {
        return log(&format!("network: still on Steam, {why}"));
    }
    room::leave();
    if epic {
        steam::replace_networking(Some(epic::networking()));
        log("network: Epic, signing in. Everyone needs mp_net_epic.");
    } else {
        steam::replace_networking(None);
        log("network: Steam");
    }
    EPIC.store(epic, Ordering::Release);
}

pub(crate) fn stop() {
    if EPIC.swap(false, Ordering::AcqRel) {
        steam::replace_networking(None);
    }
}

pub(crate) extern "C" fn epic_command(_: Ptr) {
    choose(true);
}

pub(crate) extern "C" fn steam_command(_: Ptr) {
    choose(false);
}
