use super::{Edit, player};
use crate::{Ptr, Text, console::log, session};
use std::collections::HashSet;
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const LEVEL_INIT_SLOT: usize = 0x0054_8CF4;
const LEVEL_INIT: usize = 0x0014_4880;
const INPUT: usize = 0x18;
const BRUSH_ENABLE: usize = 0x0017_2B00;
const FADE_START: usize = 0x0017_7540;
const FADE_END: usize = 0x0011_2C90;
const OCCLUDE: usize = 0x0029_5F10;
const FADE_START_AT: usize = 0x36C;
const FADE_END_AT: usize = 0x370;
const VALUE: usize = 0x08;
const VALUE_KIND: usize = 0x18;
const FLOAT: u32 = 1;

static LEVEL_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ENABLE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static START_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static END_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static OCCLUDE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

static COVERS: Mutex<Vec<String>> = Mutex::new(Vec::new());

type LevelInit = unsafe extern "thiscall" fn(Ptr, Text, Text, Text, Text, u32, u32, u32) -> bool;
type Input = unsafe extern "thiscall" fn(Ptr, *mut Ptr);

pub(super) const EDITS: &[Edit] = &[
    Edit::hook(
        LEVEL_INIT_SLOT,
        LEVEL_INIT,
        || level_init as *const () as usize,
        &LEVEL_ORIGINAL,
    ),
    Edit::hook(
        0x006B_0C6C + INPUT,
        BRUSH_ENABLE,
        || brush_enable as *const () as usize,
        &ENABLE_ORIGINAL,
    ),
    Edit::hook(
        0x006A_2CA8 + INPUT,
        FADE_START,
        || fade_start as *const () as usize,
        &START_ORIGINAL,
    ),
    Edit::hook(
        0x006A_2CE4 + INPUT,
        FADE_END,
        || fade_end as *const () as usize,
        &END_ORIGINAL,
    ),
    Edit::hook(
        0x006A_5DF0 + INPUT,
        OCCLUDE,
        || occlude as *const () as usize,
        &OCCLUDE_ORIGINAL,
    ),
];

#[derive(Default)]
struct Entity<'a> {
    class: &'a str,
    name: &'a str,
    outputs: Vec<(&'a str, &'a str)>,
}

fn read(entities: &str) -> Vec<Entity<'_>> {
    let mut all = Vec::new();
    let mut entity = Entity::default();
    for line in entities.lines() {
        if line.trim() == "}" {
            all.push(std::mem::take(&mut entity));
            continue;
        }
        let mut quoted = line.split('"');
        let (Some(key), Some(value)) = (quoted.nth(1), quoted.nth(1)) else {
            continue;
        };
        match key {
            "classname" => entity.class = value,
            "targetname" => entity.name = value,
            _ => {
                let mut parts = value.split(['\x1b', ',']);
                if let (true, Some(target), Some(input)) =
                    (key.starts_with("On"), parts.next(), parts.next())
                {
                    entity.outputs.push((target, input));
                }
            }
        }
    }
    all
}

fn covers(entities: &str) -> Vec<String> {
    let all = read(entities);
    let named = |class: &str| -> HashSet<String> {
        all.iter()
            .filter(|entity| entity.class == class && !entity.name.is_empty())
            .map(|entity| entity.name.to_ascii_lowercase())
            .collect()
    };
    let portals = named("func_areaportal");
    let brushes = named("func_brush");
    let mut found: Vec<String> = all
        .iter()
        .filter(|entity| entity.class == "trigger_multiple")
        .filter(|entity| {
            entity.outputs.iter().any(|(target, input)| {
                (input.eq_ignore_ascii_case("Close") || input.eq_ignore_ascii_case("TurnOn"))
                    && portals.contains(&target.to_ascii_lowercase())
            })
        })
        .flat_map(|entity| &entity.outputs)
        .filter(|(_, input)| input.eq_ignore_ascii_case("Enable"))
        .map(|(target, _)| target.to_ascii_lowercase())
        .filter(|target| brushes.contains(target))
        .collect();
    found.sort();
    found.dedup();
    found
}

fn begin(entities: &str) {
    let found = covers(entities);
    if !found.is_empty() {
        log(&format!(
            "covers: {} stay open in co-op: {}",
            found.len(),
            found.join(", ")
        ));
    }
    if let Ok(mut covers) = COVERS.lock() {
        *covers = found;
    }
}

unsafe extern "thiscall" fn level_init(
    this: Ptr,
    map: Text,
    entities: Text,
    old: Text,
    landmark: Text,
    load: u32,
    background: u32,
    more: u32,
) -> bool {
    if !entities.is_null() {
        begin(&unsafe { CStr::from_ptr(entities) }.to_string_lossy());
    }
    let original: LevelInit =
        unsafe { std::mem::transmute(LEVEL_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(this, map, entities, old, landmark, load, background, more) }
}

unsafe fn is_cover(brush: Ptr) -> bool {
    let name = unsafe { player::name(brush) }.to_bytes();
    COVERS.lock().is_ok_and(|covers| {
        covers
            .iter()
            .any(|cover| name.eq_ignore_ascii_case(cover.as_bytes()))
    })
}

unsafe fn run(original: &AtomicUsize, this: Ptr, data: *mut Ptr) {
    let run: Input = unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    unsafe { run(this, data) };
}

unsafe extern "thiscall" fn brush_enable(this: Ptr, data: *mut Ptr) {
    if !session::coop_active() || !unsafe { is_cover(this) } {
        unsafe { run(&ENABLE_ORIGINAL, this, data) };
    }
}

unsafe extern "thiscall" fn occlude(this: Ptr, data: *mut Ptr) {
    if !session::coop_active() {
        unsafe { run(&OCCLUDE_ORIGINAL, this, data) };
    }
}

unsafe fn shrinks(this: Ptr, data: *mut Ptr, at: usize) -> bool {
    let kind = unsafe { *data.byte_add(VALUE_KIND).cast::<u32>() };
    let wanted = unsafe { *data.byte_add(VALUE).cast::<f32>() };
    let known = unsafe { *this.byte_add(at).cast::<f32>() };
    kind != FLOAT || wanted < known
}

unsafe extern "thiscall" fn fade_start(this: Ptr, data: *mut Ptr) {
    if !session::coop_active() || !unsafe { shrinks(this, data, FADE_START_AT) } {
        unsafe { run(&START_ORIGINAL, this, data) };
    }
}

unsafe extern "thiscall" fn fade_end(this: Ptr, data: *mut Ptr) {
    if !session::coop_active() || !unsafe { shrinks(this, data, FADE_END_AT) } {
        unsafe { run(&END_ORIGINAL, this, data) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "{\n\"targetname\" \"Portal_1\"\n\"classname\" \"func_areaportal\"\n}\n\
        {\n\"classname\" \"func_brush\"\n\"targetname\" \"black_1\"\n}\n\
        {\n\"classname\" \"func_brush\"\n\"targetname\" \"rubble\"\n}\n\
        {\n\"classname\" \"func_brush\"\n\"targetname\" \"backlight\"\n}\n\
        {\n\"classname\" \"func_door\"\n\"targetname\" \"door\"\n}\n\
        {\n\"OnTrigger\" \"BLACK_1\x1bEnable\x1b\x1b0\x1b-1\"\n\
        \"OnTrigger\" \"portal_1\x1bClose\x1b\x1b0\x1b-1\"\n\
        \"OnTrigger\" \"camera\x1bEnable\x1b\x1b0\x1b-1\"\n\"classname\" \"trigger_multiple\"\n}\n\
        {\n\"classname\" \"logic_relay\"\n\"OnTrigger\" \"rubble\x1bEnable\x1b\x1b0\x1b-1\"\n\
        \"OnTrigger\" \"portal_1\x1bClose\x1b\x1b0\x1b-1\"\n}\n\
        {\n\"classname\" \"trigger_multiple\"\n\"OnTrigger\" \"backlight\x1bEnable\x1b\x1b0\x1b-1\"\n\
        \"OnTrigger\" \"door\x1bClose\x1b\x1b0\x1b-1\"\n}\n";

    #[test]
    fn only_what_hides_a_closed_portal_is_a_cover() {
        assert_eq!(covers(MAP), ["black_1"]);
        assert!(covers("").is_empty());
    }

    #[test]
    fn a_view_only_grows() {
        let mut window = [0.0_f32; 0x380 / 4];
        window[FADE_END_AT / 4] = 700.0;
        let this: Ptr = window.as_mut_ptr().cast();
        let shrinks_to = |wanted: f32, kind: u32| {
            let mut data = [0_u32; 12];
            data[VALUE / 4] = wanted.to_bits();
            data[VALUE_KIND / 4] = kind;
            unsafe { shrinks(this, data.as_mut_ptr().cast(), FADE_END_AT) }
        };
        assert!(shrinks_to(0.0, FLOAT));
        assert!(shrinks_to(1.0, FLOAT));
        assert!(!shrinks_to(700.0, FLOAT));
        assert!(!shrinks_to(1000.0, FLOAT));
        assert!(shrinks_to(1000.0, 0));
    }
}
