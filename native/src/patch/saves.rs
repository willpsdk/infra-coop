//! Keeps co-op saves in a folder of their own. The game then manages them like
//! any others: autosaves, quick saves, slots, thumbnails and the load screen.

use super::restore::retry;
use super::{Edit, engine_base};
use crate::{CStr, Ptr, Text, checkpoint, console::log, room, session};
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

// CGameServer's number of player slots, engine.dll 6905.
const SLOTS: usize = 0x0063_FC5C;
const FOLDER: &str = "coop/";

static FOLDER_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SAVE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static EXISTS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SAME_MAP_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Folder = unsafe extern "thiscall" fn(Ptr) -> Text;
type Exists = unsafe extern "thiscall" fn(Ptr, Text) -> bool;
type Compare = unsafe extern "C" fn(Text, Text) -> i32;
type Save = unsafe extern "thiscall" fn(Ptr, Text, Text, u32, u32, Text, Text) -> i32;

pub(super) const EDITS: &[Edit] = &[
    // CSaveRestore::GetSaveDir
    Edit::hook(
        0x0036_4894,
        0x0018_EA00,
        || folder as *const () as usize,
        &FOLDER_ORIGINAL,
    ),
    // CSaveRestore::SaveGameSlot
    Edit::hook(
        0x0036_48B0,
        0x0019_1330,
        || save as *const () as usize,
        &SAVE_ORIGINAL,
    ),
    Edit::hook(
        0x0036_4888,
        0x0018_D1B0,
        || save_exists as *const () as usize,
        &EXISTS_ORIGINAL,
    ),
    Edit::call(
        0x0018_E5C6,
        0x0025_C120,
        || same_map as *const () as usize,
        &SAME_MAP_ORIGINAL,
    ),
];

// Whether saves belong to co-op at this moment: in a game for two, or in the
// menu of someone who hosts a room.
pub(crate) fn coop() -> bool {
    checkpoint::loading()
        || engine_base().is_some_and(|base| unsafe { *((base + SLOTS) as *const i32) } > 1)
        || room::hosting() && !session::story_active()
}

unsafe extern "thiscall" fn save_exists(this: Ptr, name: Text) -> bool {
    if retry::is_guest() && !session::has_map() {
        log("saves: only the host can load a save in co-op");
        return false;
    }
    let original: Exists = unsafe { std::mem::transmute(EXISTS_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(this, name) }
}

unsafe extern "C" fn same_map(saved: Text, current: Text) -> i32 {
    if coop() {
        return 1;
    }
    let original: Compare =
        unsafe { std::mem::transmute(SAME_MAP_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(saved, current) }
}

// The two forms of the co-op folder: for the engine, and on the disk.
static PLACE: OnceLock<Option<(CString, PathBuf)>> = OnceLock::new();

fn prepare(stock: Text) -> Option<(CString, PathBuf)> {
    let stock = unsafe { CStr::from_ptr(stock) }.to_str().ok()?;
    let name = format!("{stock}{FOLDER}");
    let game = std::env::current_exe().ok()?.parent()?.join("infra");
    let path = game.join(&name);
    std::fs::create_dir_all(&path).ok()?;
    // Checkpoints used to sit among the single-player saves.
    for kind in ["sav", "tga"] {
        let old = game.join(stock).join(format!("infra_mp_checkpoint.{kind}"));
        let new = path.join(format!("autosave.{kind}"));
        if old.exists() && !new.exists() {
            let copied = std::fs::copy(&old, &new).is_ok();
            log(&format!(
                "saves: brought the old checkpoint along: {copied}"
            ));
        }
    }
    Some((CString::new(name).ok()?, path))
}

unsafe extern "thiscall" fn folder(this: Ptr) -> Text {
    let original: Folder = unsafe { std::mem::transmute(FOLDER_ORIGINAL.load(Ordering::Acquire)) };
    let stock = unsafe { original(this) };
    if stock.is_null() || !coop() {
        return stock;
    }
    PLACE
        .get_or_init(|| prepare(stock))
        .as_ref()
        .map_or(stock, |(name, _)| name.as_ptr())
}

// The co-op folder. None until the game has asked for it.
fn path() -> Option<&'static PathBuf> {
    PLACE.get()?.as_ref().map(|(_, path)| path)
}

pub(crate) fn exists(name: &str) -> bool {
    path().is_some_and(|path| path.join(format!("{name}.sav")).is_file())
}

// Names from most to least recent.
pub(crate) fn all() -> Vec<String> {
    let mut saves: Vec<_> = path()
        .and_then(|path| path.read_dir().ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|item| {
            let name = item.file_name().to_str()?.strip_suffix(".sav")?.to_owned();
            Some((item.metadata().ok()?.modified().ok()?, name))
        })
        .collect();
    saves.sort_by(|a, b| b.cmp(a));
    saves.into_iter().map(|(_, name)| name).collect()
}

unsafe extern "thiscall" fn save(
    this: Ptr,
    name: Text,
    comment: Text,
    a: u32,
    b: u32,
    map: Text,
    title: Text,
) -> i32 {
    let original: Save = unsafe { std::mem::transmute(SAVE_ORIGINAL.load(Ordering::Acquire)) };
    let saved = unsafe { original(this, name, comment, a, b, map, title) };
    if saved != 0 && !name.is_null() && coop() {
        checkpoint::saved(unsafe { CStr::from_ptr(name) });
    }
    saved
}

// Makes sure the folder is known before the game itself has asked for it.
pub(crate) fn find() {
    type Get = unsafe extern "C" fn() -> Text;
    // The client's way to ask for the save folder, which ignores its object.
    const GET: usize = 0x0007_20D0;
    if let Some(base) = engine_base() {
        let get: Get = unsafe { std::mem::transmute(base + GET) };
        unsafe { get() };
    }
}
