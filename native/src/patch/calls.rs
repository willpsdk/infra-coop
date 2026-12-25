//! Phone calls and radio talks reach both players. The game plays a call from the player
//! who triggered it, so the partner only heard it when standing close enough.
//! Here each player gets a call of their own, as if they were holding the phone.

use super::Edit;
use super::player::{self, GUEST, HOST};
use crate::{Ptr, Text, session::coop_active};
use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};

// server.dll 6905: CSceneEntity::DispatchStartSpeak, which also captions.
const SPEAK: usize = 0x001F_E790;
const SCENE_FILE: usize = 0x364;
// engine.dll 6905: CVEngineServer::Message_DetermineMulticastRecipients.
const RECIPIENTS: usize = 0x0013_0CF0;

static SPEAK_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static RECIPIENTS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
// The only player the current line is for, or 0.
static LISTENER: AtomicUsize = AtomicUsize::new(0);

type Speak = unsafe extern "thiscall" fn(Ptr, Ptr, Ptr, Ptr, i32);
type Recipients = unsafe extern "thiscall" fn(Ptr, bool, *const [f32; 3], *mut [u32; 2]);

const fn speak_slot(rva: usize) -> Edit {
    Edit::hook(rva, SPEAK, || speak as *const () as usize, &SPEAK_ORIGINAL)
}

// The same slot in CSceneEntity and CInstancedSceneEntity.
pub(super) const SERVER_EDITS: &[Edit] = &[speak_slot(0x0058_2FE0), speak_slot(0x0058_36E0)];

pub(super) const ENGINE_EDITS: &[Edit] = &[Edit::hook(
    0x0035_3790,
    RECIPIENTS,
    || recipients as *const () as usize,
    &RECIPIENTS_ORIGINAL,
)];

// Every scene in the game's maps where someone talks to Mark from elsewhere.
const PHONES: &[&str] = &["phonecall", "payphone"];
const RADIOS: &[&str] = &[
    "powerstation_robin_",
    "powerstation2_",
    "npp_",
    "reactor_",
    "fields_boss_",
];
// Scenes from the same levels that happen face to face, or to Mark alone.
const IN_PERSON: &[&str] = &["powerstation2_intro", "npp_carla", "npp_amit", "npp_mark"];

fn is_call(scene_file: &[u8], from_player: bool) -> bool {
    let file = String::from_utf8_lossy(scene_file).to_ascii_lowercase();
    let name = file.rsplit(['/', '\\']).next().unwrap_or_default();
    let starts = |names: &[&str]| names.iter().any(|start| name.starts_with(start));
    PHONES.iter().any(|part| name.contains(part))
        || from_player && starts(RADIOS) && !starts(IN_PERSON)
}

unsafe extern "thiscall" fn speak(this: Ptr, scene: Ptr, actor: Ptr, event: Ptr, level: i32) {
    let original: Speak = unsafe { std::mem::transmute(SPEAK_ORIGINAL.load(Ordering::Acquire)) };
    let file = unsafe { *this.byte_add(SCENE_FILE).cast::<Text>() };
    // A radio's voice is spoken by the player entity, a tape recorder's is not.
    let from_player = [HOST, GUEST]
        .into_iter()
        .any(|slot| unsafe { player::connected(slot) } == Some(actor));
    let call = !file.is_null() && is_call(unsafe { CStr::from_ptr(file) }.to_bytes(), from_player);
    if !call || actor.is_null() || !coop_active() {
        return unsafe { original(this, scene, actor, event, level) };
    }
    for slot in [HOST, GUEST] {
        if let Some(player) = unsafe { player::connected(slot) } {
            LISTENER.store(slot, Ordering::Release);
            unsafe { original(this, scene, player, event, level) };
        }
    }
    LISTENER.store(0, Ordering::Release);
}

unsafe extern "thiscall" fn recipients(
    engine: Ptr,
    nearby: bool,
    origin: *const [f32; 3],
    players: *mut [u32; 2],
) {
    match LISTENER.load(Ordering::Acquire) {
        0 => {
            let original: Recipients =
                unsafe { std::mem::transmute(RECIPIENTS_ORIGINAL.load(Ordering::Acquire)) };
            unsafe { original(engine, nearby, origin, players) };
        }
        slot => unsafe { *players = [1 << (slot - 1), 0] },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_and_radio_talks_are_shared() {
        let shared: &[&[u8]] = &[
            b"scenes/player_phonecall_reserve1.vcd",
            b"scenes/Ending_PhoneCall_good.vcd",
            b"scenes\\tower_payphone_dock.vcd",
            b"scenes/powerstation_robin_introduction.vcd",
            b"scenes/powerstation2_viewports.vcd",
            b"scenes/npp_player_arrive.vcd",
            b"scenes/reactor_ snw_controls_locked.vcd",
            b"scenes/fields_boss_helicopter.vcd",
        ];
        assert!(shared.iter().all(|file| is_call(file, true)));
        // The payphone's receiver speaks through an entity of its own.
        assert!(is_call(b"scenes/tower_payphone_corruption.vcd", false));
        assert!(!is_call(b"scenes/reactor_snw_tape.vcd", false));
        let local: &[&[u8]] = &[
            b"scenes/npp_carla_amit_start.vcd",
            b"scenes/powerstation2_intro.vcd",
            b"scenes/player_monologue_moonshine.vcd",
            b"scenes/office_intro_start.vcd",
            b"",
        ];
        assert!(!local.iter().any(|file| is_call(file, true)));
    }

    #[test]
    fn a_line_goes_to_its_listener_only() {
        let mut players = [u32::MAX; 2];
        LISTENER.store(GUEST, Ordering::Release);
        unsafe { recipients(std::ptr::null_mut(), true, &[0.0; 3], &mut players) };
        LISTENER.store(0, Ordering::Release);
        assert_eq!(players, [2, 0]);
    }
}
