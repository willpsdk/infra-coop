use super::super::menu;
use crate::command::method;
use crate::talk::stage::lock;
use crate::{Ptr, console::log};
use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::Mutex;

const FILE: &str = "infra_mp_volumes.txt";
const SET_VALUE: usize = 0x2DC / 4;
const VALUE: usize = 0x2E0 / 4;
const MOST: i32 = 10;
const ROWS: [&CStr; 2] = [c"slider_voicevolume", c"slider_radiovolume"];
const NAMES: [&str; 2] = ["voice", "radio"];

static VOLUMES: Mutex<Option<Volumes>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Volumes([i32; 2]);

impl Volumes {
    fn read(text: &str) -> Self {
        let words: Vec<&str> = text
            .trim_start_matches('\u{feff}')
            .split_whitespace()
            .collect();
        Self(NAMES.map(|name| {
            words
                .windows(2)
                .find(|pair| pair[0] == name)
                .and_then(|pair| pair[1].parse().ok())
                .map_or(MOST, |step: i32| step.clamp(0, MOST))
        }))
    }

    fn write(self) -> String {
        let [voice, radio] = self.0;
        format!("{} {voice}\n{} {radio}\n", NAMES[0], NAMES[1])
    }

    fn loud(self) -> [f32; 2] {
        self.0.map(|step| step as f32 / MOST as f32)
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::plugin_folder()?.parent()?.join("cfg").join(FILE))
}

fn known() -> Volumes {
    *lock(&VOLUMES).get_or_insert_with(|| {
        let text = file().and_then(|file| std::fs::read_to_string(file).ok());
        Volumes::read(&text.unwrap_or_default())
    })
}

pub(super) fn now() -> [f32; 2] {
    known().loud()
}

pub(super) unsafe fn show(page: Ptr) {
    type SetValue = unsafe extern "thiscall" fn(Ptr, i32, bool);
    for (row, step) in ROWS.into_iter().zip(known().0) {
        unsafe {
            if let Some(slider) = menu::child(page, row) {
                let set: SetValue = std::mem::transmute(method(slider, SET_VALUE));
                set(slider, step, false);
            }
        }
    }
}

pub(super) unsafe fn apply(page: Ptr) {
    type Value = unsafe extern "thiscall" fn(Ptr) -> i32;
    let before = known();
    let mut volumes = before;
    for (row, step) in ROWS.into_iter().zip(&mut volumes.0) {
        unsafe {
            if let Some(slider) = menu::child(page, row) {
                let value: Value = std::mem::transmute(method(slider, VALUE));
                *step = value(slider).clamp(0, MOST);
            }
        }
    }
    if volumes == before {
        return;
    }
    *lock(&VOLUMES) = Some(volumes);
    if !file().is_some_and(|file| std::fs::write(file, volumes.write()).is_ok()) {
        log("voice: the volumes could not be remembered");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes_survive_being_written_down() {
        let volumes = Volumes([3, 0]);
        assert_eq!(Volumes::read(&volumes.write()), volumes);
        assert_eq!(volumes.loud(), [0.3, 0.0]);
    }

    #[test]
    fn everything_is_as_loud_as_ever_at_first() {
        assert_eq!(Volumes::read("").loud(), [1.0, 1.0]);
        assert_eq!(Volumes::read("radio 40\nvoice x"), Volumes([10, 10]));
    }
}
