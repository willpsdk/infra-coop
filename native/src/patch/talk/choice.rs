//! Which microphone the player wants: a row in INFRA's own audio settings, and a
//! small file that remembers it.

use super::super::{Edit, client_base, menu, outfit};
use super::volumes;
use crate::talk::sound::{Microphone, microphones};
use crate::talk::stage::lock;
use crate::{Ptr, Text, console::log};
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

// client.dll 6905. CINFRAOptionsMenu, and the buttons that go through a list.
const CHOOSE_ALL: usize = 0x001D_2230;
const ON_COMMAND: usize = 0x001D_44A0;
const ADD: usize = 0x001D_80F0;
const CLEAR: usize = 0x001D_8190;
const CHOOSE: usize = 0x001D_7DE0;
const CHOSEN: usize = 0x001D_7740;
const ROW: &std::ffi::CStr = c"button_microphone";
const FILE: &str = "infra_mp_microphone.txt";
// What fits on the phone.
const WIDTH: usize = 17;

static CHOOSE_ALL_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static COMMAND_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(in crate::patch) const EDITS: &[Edit] = &[
    // Where a page of the settings shows what is chosen now.
    Edit::call(
        0x001D_4483,
        CHOOSE_ALL,
        || choose_all as *const () as usize,
        &CHOOSE_ALL_ORIGINAL,
    ),
    Edit::hook(
        0x004E_D71C,
        ON_COMMAND,
        || on_command as *const () as usize,
        &COMMAND_ORIGINAL,
    ),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Choice {
    // The one that Steam or Windows takes.
    #[default]
    Usual,
    Off,
    This(Microphone),
}

static CHOICE: Mutex<Option<Choice>> = Mutex::new(None);
// What the page that is open offers.
static OFFERED: Mutex<Vec<Choice>> = Mutex::new(Vec::new());

impl Choice {
    fn write(&self) -> String {
        match self {
            Self::Usual => "default\n".into(),
            Self::Off => "off\n".into(),
            Self::This(one) => format!("{}\n{}\n", one.id, one.name),
        }
    }

    fn read(text: &str) -> Self {
        let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
        match lines.next() {
            None | Some("" | "default") => Self::Usual,
            Some("off") => Self::Off,
            Some(id) => Self::This(Microphone {
                id: id.into(),
                name: lines.next().unwrap_or("Microphone").into(),
            }),
        }
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::plugin_folder()?.parent()?.join("cfg").join(FILE))
}

pub(super) fn now() -> Choice {
    let mut choice = lock(&CHOICE);
    choice
        .get_or_insert_with(|| {
            let text = file().and_then(|file| std::fs::read_to_string(file).ok());
            Choice::read(&text.unwrap_or_default())
        })
        .clone()
}

fn choose(choice: Choice) {
    if now() == choice {
        return;
    }
    let kept = file().is_some_and(|file| std::fs::write(file, choice.write()).is_ok());
    if !kept {
        log("voice: the microphone could not be remembered");
    }
    *lock(&CHOICE) = Some(choice);
}

// "Microphone (2- Some Headset)" is what one end of "Some Headset" is called.
fn parts(name: &str) -> [&str; 2] {
    let split = name
        .split_once('(')
        .and_then(|(end, rest)| Some((end.trim(), rest.rsplit_once(')')?.0.trim())))
        .filter(|(end, device)| !end.is_empty() && !device.is_empty());
    let Some((end, device)) = split else {
        return [name; 2];
    };
    // Windows counts devices that are alike.
    let number = device.split_once("- ");
    let device = number
        .filter(|(number, _)| number.bytes().all(|x| x.is_ascii_digit()))
        .map_or(device, |(_, device)| device);
    [device, end]
}

fn fitting(name: &str) -> String {
    if name.chars().count() <= WIDTH {
        return name.into();
    }
    let start: String = name.chars().take(WIDTH - 2).collect();
    format!("{}...", start.trim_end())
}

// By the device, or by its end if several look the same otherwise.
fn title(one: &Microphone, all: &[Microphone]) -> String {
    for part in 0..2 {
        let title = |one: &Microphone| fitting(parts(&one.name)[part]);
        let mine = title(one);
        if all.iter().filter(|other| title(other) == mine).count() == 1 {
            return mine;
        }
    }
    fitting(&one.name)
}

// Everything there is to choose from, as it is shown.
fn offers(found: Vec<Microphone>, now: &Choice) -> Vec<(Choice, String)> {
    let mut found = found;
    if let Choice::This(one) = now
        && !found.iter().any(|other| other.id == one.id)
    {
        // It may only be unplugged for the moment.
        found.push(one.clone());
    }
    let mut all = vec![(Choice::Usual, "Default".to_owned())];
    for one in &found {
        all.push((Choice::This(one.clone()), title(one, &found)));
    }
    all.push((Choice::Off, "Off".to_owned()));
    all
}

unsafe extern "thiscall" fn choose_all(page: Ptr, inside: Ptr) {
    type ChooseAll = unsafe extern "thiscall" fn(Ptr, Ptr);
    unsafe {
        let row = menu::child(page, ROW);
        if let Some(row) = row {
            fill(row);
        }
        outfit::page::fill(page);
        let original: ChooseAll = std::mem::transmute(CHOOSE_ALL_ORIGINAL.load(Ordering::Acquire));
        original(page, inside);
        if let Some(row) = row {
            show(row);
        }
        volumes::show(page);
        outfit::page::show(page);
    }
}

pub(in crate::patch) unsafe fn offer<'a>(row: Ptr, names: impl Iterator<Item = &'a str>) {
    type Clear = unsafe extern "thiscall" fn(Ptr);
    type Add = unsafe extern "thiscall" fn(Ptr, i32, *const [usize; 4]);
    let Some(base) = client_base() else { return };
    unsafe {
        let clear: Clear = std::mem::transmute(base + CLEAR);
        let add: Add = std::mem::transmute(base + ADD);
        clear(row);
        for (key, name) in (0..).zip(names) {
            let name = CString::new(name).unwrap_or_default();
            // A CUtlString whose text belongs to somebody else.
            let text = [
                name.as_ptr() as usize,
                0,
                usize::MAX,
                name.as_bytes_with_nul().len(),
            ];
            add(row, key, &raw const text);
        }
    }
}

pub(in crate::patch) unsafe fn put(row: Ptr, key: i32) {
    type Choose = unsafe extern "thiscall" fn(Ptr, i32);
    let Some(base) = client_base() else { return };
    let choose: Choose = unsafe { std::mem::transmute(base + CHOOSE) };
    unsafe { choose(row, key) };
}

pub(in crate::patch) unsafe fn chosen(row: Ptr) -> Option<i32> {
    type Chosen = unsafe extern "thiscall" fn(Ptr) -> i32;
    let chosen: Chosen = unsafe { std::mem::transmute(client_base()? + CHOSEN) };
    Some(unsafe { chosen(row) })
}

unsafe fn fill(row: Ptr) {
    // Windows wants to be asked in a way that the game's own thread may not be
    // set up for.
    let found = std::thread::spawn(microphones).join().unwrap_or_default();
    let offers = offers(found, &now());
    unsafe { offer(row, offers.iter().map(|(_, name)| name.as_str())) };
    *lock(&OFFERED) = offers.into_iter().map(|(choice, _)| choice).collect();
}

// Goes to what is chosen now.
unsafe fn show(row: Ptr) {
    let now = now();
    let same = |one: &Choice| match (one, &now) {
        (Choice::This(one), Choice::This(now)) => one.id == now.id,
        (one, now) => one == now,
    };
    let key = lock(&OFFERED).iter().position(same).unwrap_or(0);
    unsafe { put(row, key as i32) };
}

unsafe extern "thiscall" fn on_command(page: Ptr, command: Text) {
    unsafe {
        if menu::text(command) == "apply" {
            volumes::apply(page);
        }
        if menu::text(command) == "apply"
            && let Some(row) = menu::child(page, ROW)
            && let Some(key) = chosen(row)
        {
            let offered = lock(&OFFERED).get(key as usize).cloned();
            if let Some(choice) = offered {
                choose(choice);
            }
        }
        let original: menu::OnCommand =
            std::mem::transmute(COMMAND_ORIGINAL.load(Ordering::Acquire));
        original(page, command);
        menu::tick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn microphone(id: &str, name: &str) -> Microphone {
        Microphone {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn a_choice_survives_being_written_down() {
        let this = Choice::This(microphone("{0.0.1.00000000}.{ab}", "Microphone (Yeti)"));
        for choice in [Choice::Usual, Choice::Off, this] {
            assert_eq!(Choice::read(&choice.write()), choice);
        }
        assert_eq!(Choice::read(""), Choice::Usual);
    }

    #[test]
    fn microphones_are_shown_by_short_names() {
        let found = vec![
            microphone("a", "Microphone (HyperX QuadCast S)"),
            microphone("b", "Line In (Realtek(R) Audio)"),
            microphone("c", "Mic (Realtek(R) Audio)"),
            microphone("d", "Webcam"),
            microphone("f", "Chat Mic (2- TC-HELICON GoXLR)"),
            microphone("g", "Sample (2- TC-HELICON GoXLR)"),
            microphone("h", "Microphone (3- USB Audio)"),
            microphone("i", "Same (Same)"),
            microphone("j", "Same (Same)"),
        ];
        let gone = Choice::This(microphone("e", "Headset (Something with a very long name)"));
        let shown: Vec<_> = offers(found, &gone)
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        assert_eq!(
            shown,
            [
                "Default",
                "HyperX QuadCast S",
                "Line In",
                "Mic",
                "Webcam",
                "Chat Mic",
                "Sample",
                "USB Audio",
                "Same (Same)",
                "Same (Same)",
                "Something with...",
                "Off"
            ]
        );
    }
}
