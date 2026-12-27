use std::ffi::{CStr, c_char, c_void};
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const PE_SIGNATURE: u32 = 0x0000_4550;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleA(name: *const c_char) -> *mut c_void;
    fn GetCurrentProcess() -> *mut c_void;
    fn VirtualProtect(
        address: *mut c_void,
        size: usize,
        new_protect: u32,
        old_protect: *mut u32,
    ) -> i32;
    fn FlushInstructionCache(process: *mut c_void, base: *const c_void, size: usize) -> i32;
}

#[derive(Clone, Copy)]
struct ModuleSpec {
    name: &'static CStr,
    timestamp: u32,
    size_of_image: u32,
}

#[derive(Clone, Copy)]
enum EditKind {
    Bytes {
        stock: &'static [u8],
        patched: &'static [u8],
    },
    // 32-bit pointer relocated relative to the owning module's runtime base.
    Pointer {
        stock_rva: usize,
        patched_rva: usize,
    },
    // 32-bit vtable slot replaced with a Rust function pointer; stores the
    // resolved original address in `orig_slot` for chaining.
    Hook {
        stock_rva: usize,
        replacement: fn() -> usize,
        orig_slot: &'static AtomicUsize,
    },
    // The same for the target of a call instruction, counted from its end.
    Call {
        stock_rva: usize,
        replacement: fn() -> usize,
        orig_slot: &'static AtomicUsize,
    },
}

#[derive(Clone, Copy)]
struct Edit {
    rva: usize,
    kind: EditKind,
}

impl Edit {
    const fn bytes(rva: usize, stock: &'static [u8], patched: &'static [u8]) -> Self {
        Self {
            rva,
            kind: EditKind::Bytes { stock, patched },
        }
    }

    const fn pointer(rva: usize, stock_rva: usize, patched_rva: usize) -> Self {
        Self {
            rva,
            kind: EditKind::Pointer {
                stock_rva,
                patched_rva,
            },
        }
    }

    const fn hook(
        rva: usize,
        stock_rva: usize,
        replacement: fn() -> usize,
        orig_slot: &'static AtomicUsize,
    ) -> Self {
        Self {
            rva,
            kind: EditKind::Hook {
                stock_rva,
                replacement,
                orig_slot,
            },
        }
    }

    // `site` is the call instruction itself.
    const fn call(
        site: usize,
        stock_rva: usize,
        replacement: fn() -> usize,
        orig_slot: &'static AtomicUsize,
    ) -> Self {
        Self {
            rva: site,
            kind: EditKind::Call {
                stock_rva,
                replacement,
                orig_slot,
            },
        }
    }

    fn resolve(self, base: usize) -> (Vec<u8>, Vec<u8>) {
        match self.kind {
            EditKind::Bytes { stock, patched } => (stock.to_vec(), patched.to_vec()),
            EditKind::Pointer {
                stock_rva,
                patched_rva,
            } => (
                (base.wrapping_add(stock_rva) as u32).to_le_bytes().to_vec(),
                (base.wrapping_add(patched_rva) as u32)
                    .to_le_bytes()
                    .to_vec(),
            ),
            EditKind::Call {
                stock_rva,
                replacement,
                orig_slot,
            } => {
                let orig = base.wrapping_add(stock_rva);
                orig_slot.store(orig, Ordering::Release);
                let end = base.wrapping_add(self.rva + 5);
                let to = |target: usize| {
                    let mut code = vec![0xE8];
                    code.extend((target.wrapping_sub(end) as u32).to_le_bytes());
                    code
                };
                (to(orig), to(replacement()))
            }
            EditKind::Hook {
                stock_rva,
                replacement,
                orig_slot,
            } => {
                let orig = base.wrapping_add(stock_rva);
                orig_slot.store(orig, Ordering::Release);
                (
                    (orig as u32).to_le_bytes().to_vec(),
                    (replacement() as u32).to_le_bytes().to_vec(),
                )
            }
        }
    }
}

struct PatchSpec {
    id: &'static str,
    module: ModuleSpec,
    edits: &'static [Edit],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    AlreadyPatched,
    ModuleMissing,
    BuildMismatch,
    ByteMismatch,
    ProtectFailed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::AlreadyPatched => "already-patched",
            Self::ModuleMissing => "module-missing",
            Self::BuildMismatch => "build-mismatch",
            Self::ByteMismatch => "byte-mismatch",
            Self::ProtectFailed => "protect-failed",
        }
    }
}

struct AppliedEdit {
    address: usize,
    stock: Vec<u8>,
}

static FAILED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static APPLIED: Mutex<Vec<AppliedEdit>> = Mutex::new(Vec::new());

const ENGINE: ModuleSpec = ModuleSpec {
    name: c"engine.dll",
    timestamp: 0x59D7_FE64,
    size_of_image: 0x0073_D000,
};

const SERVER: ModuleSpec = ModuleSpec {
    name: c"server.dll",
    timestamp: 0x59DF_759D,
    size_of_image: 0x0091_8000,
};

const CLIENT: ModuleSpec = ModuleSpec {
    name: c"client.dll",
    timestamp: 0x5A37_EABC,
    size_of_image: 0x0085_F000,
};

const MATCHMAKING: ModuleSpec = ModuleSpec {
    name: c"matchmaking.dll",
    timestamp: 0x59D7_B68D,
    size_of_image: 0x0008_6000,
};

const BITS_5: &[u8] = &5i32.to_le_bytes();
const BITS_0: &[u8] = &0i32.to_le_bytes();
const SPROP_CELL_COORD: &[u8] = &0x0001_0000u32.to_le_bytes();
const SPROP_NOSCALE: &[u8] = &0x0000_0004u32.to_le_bytes();

const ACT_IDLE: i32 = 1;
const ACT_WALK: i32 = 6;

mod aboard;
mod achievements;
pub(crate) mod badge;
mod button;
mod calls;
pub(crate) mod cameras;
mod character;
mod climb;
pub(crate) mod computer;
mod covers;
mod cutters;
mod doors;
mod earshot;
mod entities;
mod flames;
mod flashlight;
pub(crate) mod held;
mod lost;
pub(crate) mod menu;
mod microphones;
mod network;
mod outfit;
mod partner;
mod passenger;
mod phone;
pub(crate) mod player;
mod pose;
mod radiation;
pub(crate) mod radio;
pub(crate) mod reading;
pub(crate) mod restore;
mod ride;
pub(crate) mod saves;
mod seat;
mod signal;
mod smooth;
pub(crate) mod spawns;
pub(crate) mod story;
pub(crate) mod talk;
pub(crate) mod team;
mod together;
mod truck;
mod unload;
mod voice;
pub(crate) mod wait;

type SelectSeqFn = unsafe extern "thiscall" fn(*mut c_void, i32) -> i32;
static ORIG_SELECT_SEQ: AtomicUsize = AtomicUsize::new(0);

unsafe extern "thiscall" fn select_weighted_sequence(this: *mut c_void, activity: i32) -> i32 {
    let orig_addr = ORIG_SELECT_SEQ.load(Ordering::Acquire);
    if orig_addr == 0 {
        return -1;
    }
    let orig: SelectSeqFn = unsafe { std::mem::transmute(orig_addr) };
    let seq = unsafe { orig(this, activity) };
    if seq >= 0 {
        return seq;
    }
    // Fallback for INFRA character models (male_animations.mdl / female_animations.mdl),
    // which only tag ACT_IDLE (1) and ACT_WALK (6) instead of ACT_MP_*.
    let fallback = match activity {
        0x1F2..=0x1F9 | 0x24C | 0x3A7 => ACT_WALK,
        _ => ACT_IDLE,
    };
    unsafe { orig(this, fallback) }
}

fn select_seq_hook_addr() -> usize {
    select_weighted_sequence as *const () as usize
}

// Mirrors the required co-op patches from patcher/patches.py for INFRA build 6905.
// For direct-origin, CRT static constructors have already populated the static
// SendProp/RecvProp structs before Load(), while SV_InitSendTables and
// ClientDLL_Init (RecvTable_Init) run after Load(), so we update the live
// prop structs and C_INFRA_Player vtable directly.
const PATCHES: &[PatchSpec] = &[
    PatchSpec {
        id: "direct-origin-server",
        module: SERVER,
        edits: &[
            // DT_PortalNonLocalPlayerExclusive XY SendProp at server+0x7E6A84
            Edit::bytes(0x007E_6A84 + 0x0C, BITS_5, BITS_0),
            Edit::bytes(0x007E_6A84 + 0x3C, SPROP_CELL_COORD, SPROP_NOSCALE),
            Edit::pointer(0x007E_6A84 + 0x40, 0x000B_8AA0, 0x000B_87E0),
            // DT_PortalNonLocalPlayerExclusive Z SendProp at server+0x7E6AD8
            Edit::bytes(0x007E_6AD8 + 0x0C, BITS_5, BITS_0),
            Edit::bytes(0x007E_6AD8 + 0x3C, SPROP_CELL_COORD, SPROP_NOSCALE),
            Edit::pointer(0x007E_6AD8 + 0x40, 0x000B_8B90, 0x000B_8840),
        ],
    },
    PatchSpec {
        id: "direct-origin-client",
        module: CLIENT,
        edits: &[
            // DT_PortalNonLocalPlayerExclusive XY RecvProp m_RecvProxyFn (+0x20)
            Edit::pointer(0x006E_0ACC + 0x20, 0x0005_1F90, 0x000C_69C0),
            // DT_PortalNonLocalPlayerExclusive Z RecvProp m_RecvProxyFn (+0x20)
            Edit::pointer(0x006E_0B08 + 0x20, 0x0005_1FF0, 0x000C_69B0),
            // C_INFRA_Player vtable +0x250
            Edit::pointer(0x004E_0D7C, 0x0005_20E0, 0x0020_FB20),
        ],
    },
    PatchSpec {
        id: "maxclients",
        module: ENGINE,
        edits: &[Edit::bytes(0x0012_3802, &[0x75], &[0xEB])],
    },
    PatchSpec {
        // CBaseServer::ConnectClient counts a guest whose game has just closed as
        // a taken slot and rejects them as "server full" until sv_timeout. The
        // next step, GetFreeClient, does the real check and lets the same
        // address take its old slot back.
        id: "guest-reconnect",
        module: ENGINE,
        edits: &[Edit::bytes(0x0013_7C54, &[0x7E], &[0xEB])],
    },
    PatchSpec {
        id: "background-fps",
        module: ENGINE,
        edits: &[Edit::bytes(
            0x001E_0F0A,
            &[0x8B, 0x90, 0x84, 0x00, 0x00, 0x00, 0x6A, 0x32, 0xFF, 0xD2],
            &[0x8B, 0x90, 0x84, 0x00, 0x00, 0x00, 0x6A, 0x00, 0xFF, 0xD2],
        )],
    },
    PatchSpec {
        id: "phone-null",
        module: SERVER,
        edits: &[
            Edit::bytes(
                0x0029_E0A7,
                &[0xCC; 9],
                &[0x85, 0xC0, 0x74, 0x6A, 0x8B, 0x10, 0xEB, 0x2F, 0xCC],
            ),
            Edit::bytes(0x0029_E0DC, &[0x8B, 0x10], &[0xEB, 0xC9]),
        ],
    },
    PatchSpec {
        id: "localplayer",
        module: SERVER,
        edits: reading::LOCAL_PLAYER,
    },
    PatchSpec {
        id: "viewcontrol-null",
        module: SERVER,
        edits: &[
            Edit::bytes(
                0x002A_4FB6,
                &[0xCC; 20],
                &[
                    0x85, 0xF6, 0x0F, 0x84, 0x31, 0x35, 0x00, 0x00, 0xF6, 0x86, 0xCC, 0x00, 0x00,
                    0x00, 0x02, 0xE9, 0xFB, 0x30, 0x00, 0x00,
                ],
            ),
            Edit::bytes(
                0x002A_80BE,
                &[0xF6, 0x86, 0xCC, 0x00, 0x00, 0x00, 0x02],
                &[0xE9, 0xF3, 0xCE, 0xFF, 0xFF, 0x90, 0x90],
            ),
        ],
    },
    PatchSpec {
        id: "anim-pose-relax",
        module: CLIENT,
        edits: &[
            // CMultiPlayerAnimState::SetupPoseParameters: do not abort AimYaw / body turning
            // when a character model lacks move_x, move_y, body_pitch, or body_yaw.
            Edit::bytes(0x001F_9911, &[0x7C, 0x39], &[0x90, 0x90]),
            Edit::bytes(0x001F_9915, &[0x78, 0x35], &[0x90, 0x90]),
            Edit::bytes(0x001F_992A, &[0x78, 0x20], &[0x90, 0x90]),
            Edit::bytes(0x001F_993F, &[0x78, 0x0B], &[0x90, 0x90]),
            // INFRA body_yaw turns the other way, so do not negate it (fchs). Otherwise
            // the partner's head points up to 90 degrees off while the feet stand still.
            Edit::bytes(0x001F_A7B9, &[0xD9, 0xE0], &[0x90, 0x90]),
        ],
    },
    PatchSpec {
        id: "anim-activity-fallback",
        module: CLIENT,
        edits: &[
            // CPortalPlayerAnimState vtable slot 12 (SelectWeightedSequence)
            Edit::hook(
                0x0050_064C,
                0x001F_B990,
                select_seq_hook_addr,
                &ORIG_SELECT_SEQ,
            ),
        ],
    },
    PatchSpec {
        id: "anim-pose-bridge",
        module: CLIENT,
        edits: pose::EDITS,
    },
    PatchSpec {
        id: "anim-character",
        module: CLIENT,
        edits: character::EDITS,
    },
    PatchSpec {
        id: "outfits",
        module: CLIENT,
        edits: outfit::EDITS,
    },
    PatchSpec {
        id: "partner-flashlight",
        module: CLIENT,
        edits: flashlight::EDITS,
    },
    PatchSpec {
        id: "partner-state",
        module: CLIENT,
        edits: partner::EDITS,
    },
    PatchSpec {
        id: "partner-ride",
        module: CLIENT,
        edits: passenger::EDITS,
    },
    PatchSpec {
        id: "truck-driver-seat",
        module: SERVER,
        edits: truck::SERVER_EDITS,
    },
    PatchSpec {
        id: "truck-driver-view",
        module: CLIENT,
        edits: truck::EDITS,
    },
    PatchSpec {
        id: "truck-door-sides",
        module: SERVER,
        edits: doors::SERVER_EDITS,
    },
    PatchSpec {
        id: "truck-passenger-door",
        module: CLIENT,
        edits: doors::EDITS,
    },
    PatchSpec {
        id: "smooth-animations",
        module: CLIENT,
        edits: smooth::EDITS,
    },
    PatchSpec {
        id: "level-wait",
        module: CLIENT,
        edits: wait::EDITS,
    },
    PatchSpec {
        id: "checkpoint-reconnect",
        module: ENGINE,
        edits: restore::EDITS,
    },
    PatchSpec {
        id: "steam-network",
        module: ENGINE,
        edits: network::EDITS,
    },
    PatchSpec {
        id: "coop-saves",
        module: ENGINE,
        edits: saves::EDITS,
    },
    PatchSpec {
        id: "coop-menu",
        module: CLIENT,
        edits: menu::EDITS,
    },
    PatchSpec {
        id: "guest-phone",
        module: CLIENT,
        edits: phone::EDITS,
    },
    PatchSpec {
        id: "screen-buttons",
        module: CLIENT,
        edits: computer::EDITS,
    },
    PatchSpec {
        id: "walkie-talkie",
        module: SERVER,
        edits: radio::EDITS,
    },
    PatchSpec {
        id: "walkie-talkie-keys",
        module: CLIENT,
        edits: radio::screen::EDITS,
    },
    PatchSpec {
        id: "voice-chat",
        module: CLIENT,
        edits: talk::EDITS,
    },
    PatchSpec {
        id: "voice-settings",
        module: CLIENT,
        edits: talk::choice::EDITS,
    },
    PatchSpec {
        id: "voice-messages",
        module: ENGINE,
        edits: talk::post::EDITS,
    },
    PatchSpec {
        id: "guest-join",
        module: ENGINE,
        edits: restore::join::ENGINE_EDITS,
    },
    PatchSpec {
        id: "guest-places",
        module: ENGINE,
        edits: restore::places::EDITS,
    },
    PatchSpec {
        // A save lists its entities by number, and the first ones are taken for
        // players. In one from a game with fewer places those are other things,
        // which get a new number instead.
        id: "older-saves",
        module: SERVER,
        edits: &[
            Edit::bytes(
                0x001F_2741,
                &[0x8B, 0x45, 0xF8, 0x50, 0x68],
                &[0x8B, 0x77, 0x20, 0xEB, 0x2A],
            ),
            Edit::bytes(0x001F_381C, &[0x52, 0x68], &[0xEB, 0x3F]),
        ],
    },
    PatchSpec {
        id: "guest-state",
        module: SERVER,
        edits: restore::join::SERVER_EDITS,
    },
    PatchSpec {
        id: "team-engine",
        module: ENGINE,
        edits: team::ENGINE_EDITS,
    },
    PatchSpec {
        id: "team-server",
        module: SERVER,
        edits: team::SERVER_EDITS,
    },
    PatchSpec {
        id: "team-client",
        module: CLIENT,
        edits: team::CLIENT_EDITS,
    },
    PatchSpec {
        id: "partner-camera",
        module: CLIENT,
        edits: held::CLIENT_EDITS,
    },
    PatchSpec {
        id: "scripted-lines",
        module: SERVER,
        edits: voice::EDITS,
    },
    PatchSpec {
        id: "calls-server",
        module: SERVER,
        edits: calls::SERVER_EDITS,
    },
    PatchSpec {
        id: "calls-engine",
        module: ENGINE,
        edits: calls::ENGINE_EDITS,
    },
    PatchSpec {
        id: "unload",
        module: ENGINE,
        edits: unload::EDITS,
    },
    PatchSpec {
        id: "story",
        module: SERVER,
        edits: story::EDITS,
    },
    PatchSpec {
        id: "covers",
        module: SERVER,
        edits: covers::EDITS,
    },
    PatchSpec {
        id: "flames",
        module: SERVER,
        edits: flames::EDITS,
    },
    PatchSpec {
        id: "earshot",
        module: SERVER,
        edits: earshot::EDITS,
    },
    PatchSpec {
        id: "microphones",
        module: SERVER,
        edits: microphones::EDITS,
    },
    PatchSpec {
        id: "radiation",
        module: SERVER,
        edits: radiation::EDITS,
    },
    PatchSpec {
        id: "wait-for-both",
        module: SERVER,
        edits: together::EDITS,
    },
    PatchSpec {
        id: "rides",
        module: SERVER,
        edits: ride::EDITS,
    },
    PatchSpec {
        id: "documents",
        module: SERVER,
        edits: reading::EDITS,
    },
    PatchSpec {
        id: "climbing",
        module: SERVER,
        edits: climb::EDITS,
    },
    PatchSpec {
        id: "bolt-cutters",
        module: SERVER,
        edits: cutters::EDITS,
    },
    PatchSpec {
        id: "achievements",
        module: MATCHMAKING,
        edits: achievements::RULE,
    },
    PatchSpec {
        id: "shared-achievements",
        module: SERVER,
        edits: achievements::SHARED,
    },
    PatchSpec {
        id: "coop-button",
        module: SERVER,
        edits: button::EDITS,
    },
    PatchSpec {
        id: "coop-death-effects",
        module: SERVER,
        edits: &[
            // Send ClearDeathEffectImmediately instead of starting the single-player
            // effect that waits for a save reload. Keep the original recipient filter.
            Edit::pointer(0x002A_2CEF, 0x005C_06A8, 0x005C_0060),
            // Skip the death-only stay-out fade. The caller still cleans up its arguments.
            Edit::bytes(0x002A_2C8D, &[0xE8, 0x3E, 0xA7, 0xF9, 0xFF], &[0x90; 5]),
        ],
    },
    PatchSpec {
        id: "coop-death-grey",
        module: CLIENT,
        edits: &[
            // C_INFRA_Player::PostDataUpdate greys the screen on every injury and
            // skips it for some kinds of fatal ones. Skip it for all of those.
            Edit::bytes(0x001B_2A8B, &[0x75, 0x43], &[0xEB, 0x43]),
        ],
    },
];

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn verify_pe_header(header: &[u8], expected_ts: u32, expected_size: u32) -> bool {
    if header.get(0..2) != Some(b"MZ") {
        return false;
    }
    let Some(pe_offset) = read_u32_le(header, 0x3C).map(|v| v as usize) else {
        return false;
    };
    let sig = read_u32_le(header, pe_offset);
    let ts = read_u32_le(header, pe_offset + 8);
    let size = read_u32_le(header, pe_offset + 0x50);
    sig == Some(PE_SIGNATURE) && ts == Some(expected_ts) && size == Some(expected_size)
}

unsafe fn write_bytes(address: *mut u8, bytes: &[u8]) -> bool {
    let mut old_protect = 0u32;
    let ok = unsafe {
        VirtualProtect(
            address.cast(),
            bytes.len(),
            PAGE_EXECUTE_READWRITE,
            &raw mut old_protect,
        )
    };
    if ok == 0 {
        return false;
    }
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), address, bytes.len());
        FlushInstructionCache(GetCurrentProcess(), address.cast(), bytes.len());
        let mut ignored = 0u32;
        VirtualProtect(address.cast(), bytes.len(), old_protect, &raw mut ignored);
    }
    true
}

pub(crate) fn engine_base() -> Option<usize> {
    module_base(ENGINE).ok()
}

pub(crate) fn client_base() -> Option<usize> {
    module_base(CLIENT).ok()
}

fn module_base(module: ModuleSpec) -> Result<usize, Outcome> {
    let base = unsafe { GetModuleHandleA(module.name.as_ptr()) };
    if base.is_null() {
        return Err(Outcome::ModuleMissing);
    }
    let header = unsafe { std::slice::from_raw_parts(base.cast::<u8>(), 0x400) };
    if !verify_pe_header(header, module.timestamp, module.size_of_image) {
        return Err(Outcome::BuildMismatch);
    }
    Ok(base as usize)
}

fn apply_one(spec: &PatchSpec, applied: &mut Vec<AppliedEdit>) -> Outcome {
    let base_addr = match module_base(spec.module) {
        Ok(base) => base,
        Err(outcome) => return outcome,
    };
    let mut resolved = Vec::with_capacity(spec.edits.len());
    let mut all_patched = true;
    let mut all_stock = true;

    for edit in spec.edits {
        let (stock, patched) = edit.resolve(base_addr);
        if stock.len() != patched.len()
            || edit.rva.saturating_add(stock.len()) > spec.module.size_of_image as usize
        {
            return Outcome::ByteMismatch;
        }
        let current =
            unsafe { std::slice::from_raw_parts((base_addr + edit.rva) as *const u8, stock.len()) };
        if current != patched.as_slice() {
            all_patched = false;
        }
        if current != stock.as_slice() {
            all_stock = false;
        }
        resolved.push((base_addr + edit.rva, stock, patched));
    }

    if all_patched {
        return Outcome::AlreadyPatched;
    }
    if !all_stock {
        return Outcome::ByteMismatch;
    }

    let start_len = applied.len();
    for (addr, stock, patched) in resolved {
        if !unsafe { write_bytes(addr as *mut u8, &patched) } {
            for done in applied.drain(start_len..).rev() {
                let _ = unsafe { write_bytes(done.address as *mut u8, &done.stock) };
            }
            return Outcome::ProtectFailed;
        }
        applied.push(AppliedEdit {
            address: addr,
            stock,
        });
    }
    Outcome::Applied
}

pub fn apply_all() -> String {
    let Ok(mut applied) = APPLIED.lock() else {
        return "patches: lock-error".into();
    };
    player::attach(module_base(SERVER).ok());
    let mut parts = Vec::with_capacity(PATCHES.len());
    let mut failed = Vec::new();
    for spec in PATCHES {
        let outcome = apply_one(spec, &mut applied);
        if !matches!(outcome, Outcome::Applied | Outcome::AlreadyPatched) {
            failed.push(format!("{}={}", spec.id, outcome.as_str()));
        }
        parts.push(format!("{}={}", spec.id, outcome.as_str()));
    }
    if let Ok(mut list) = FAILED.lock() {
        *list = failed;
    }
    format!("patches: {}", parts.join(" "))
}

pub fn summary() -> String {
    match FAILED.lock() {
        Ok(failed) if failed.is_empty() => "patches=ok".into(),
        Ok(failed) => format!("patches_failed=[{}]", failed.join(" ")),
        Err(_) => "patches=unknown".into(),
    }
}

pub fn revert_all() -> usize {
    let Ok(mut applied) = APPLIED.lock() else {
        return 0;
    };
    let mut reverted = 0;
    for edit in applied.drain(..).rev() {
        if unsafe { write_bytes(edit.address as *mut u8, &edit.stock) } {
            reverted += 1;
        }
    }
    reverted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pe_header_validation_checks_signature_timestamp_and_size() {
        let mut buf = vec![0u8; 0x200];
        buf[0..2].copy_from_slice(b"MZ");
        buf[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        buf[0x80..0x84].copy_from_slice(&PE_SIGNATURE.to_le_bytes());
        buf[0x88..0x8C].copy_from_slice(&ENGINE.timestamp.to_le_bytes());
        buf[0xD0..0xD4].copy_from_slice(&ENGINE.size_of_image.to_le_bytes());

        assert!(verify_pe_header(
            &buf,
            ENGINE.timestamp,
            ENGINE.size_of_image
        ));
        assert!(!verify_pe_header(
            &buf,
            ENGINE.timestamp + 1,
            ENGINE.size_of_image
        ));
        assert!(!verify_pe_header(
            &buf,
            ENGINE.timestamp,
            ENGINE.size_of_image + 0x1000
        ));
        buf[0] = b'X';
        assert!(!verify_pe_header(
            &buf,
            ENGINE.timestamp,
            ENGINE.size_of_image
        ));
    }

    #[test]
    fn patch_table_lengths_and_bounds_match() {
        for spec in PATCHES {
            assert!(!spec.edits.is_empty(), "empty patch {}", spec.id);
            for edit in spec.edits {
                let (stock, patched) = edit.resolve(0x2000_0000);
                assert!(!stock.is_empty(), "empty edit {}", spec.id);
                assert_eq!(stock.len(), patched.len(), "len mismatch {}", spec.id);
                assert_ne!(stock, patched, "noop edit {}", spec.id);
                assert!(
                    edit.rva + stock.len() <= spec.module.size_of_image as usize,
                    "rva out of image {}",
                    spec.id
                );
            }
        }
    }

    // The second of two patches in one place would find the first one there, and
    // not be applied at all.
    #[test]
    fn no_two_patches_change_the_same_place() {
        let mut places: Vec<_> = PATCHES
            .iter()
            .flat_map(|spec| spec.edits.iter().map(move |edit| (spec, edit)))
            .map(|(spec, edit)| {
                let end = edit.rva + edit.resolve(0x2000_0000).0.len();
                (spec.module.name, edit.rva, end, spec.id)
            })
            .collect();
        places.sort();
        for pair in places.windows(2) {
            let ((module, _, end, one), (other_module, start, _, two)) = (pair[0], pair[1]);
            assert!(
                module != other_module || end <= start,
                "{one} and {two} both change {start:#x}"
            );
        }
    }

    #[test]
    fn pointer_edits_relocate_with_runtime_base() {
        let edit = Edit::pointer(0x4E_0D7C, 0x0005_20E0, 0x0020_FB20);
        let (stock, patched) = edit.resolve(0x5500_0000);
        assert_eq!(stock, 0x5505_20E0u32.to_le_bytes());
        assert_eq!(patched, 0x5520_FB20u32.to_le_bytes());
    }
}
