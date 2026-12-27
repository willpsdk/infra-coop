use super::{Edit, player};
use crate::{Ptr, Text, console::log, session};
use std::ffi::CStr;
use std::ptr::null;
use std::sync::atomic::{AtomicUsize, Ordering};

const STOP: usize = 0x0017_E4D0;
const EVENTS: usize = 0x0068_8218;
const TARGET: usize = 0x04;
const INPUT: usize = 0x08;
const NEXT: usize = 0x30;
const MOST: usize = 20_000;

static STOP_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

const VALVE_SHUT: &CStr = c"furn_particle_4";
const FIRES: [&str; 7] = ["1", "2", "3", "4", "room", "valve", "stairs"];

type Input = unsafe extern "thiscall" fn(Ptr, *mut Ptr);

pub(super) const EDITS: &[Edit] = &[Edit::hook(
    0x006B_45A0 + 0x18,
    STOP,
    || stop as *const () as usize,
    &STOP_ORIGINAL,
)];

fn lights(target: &CStr, input: &CStr) -> bool {
    let (Ok(target), Ok(input)) = (target.to_str(), input.to_str()) else {
        return false;
    };
    let target = target.to_ascii_lowercase();
    let fire = target.strip_prefix("furn_particle_").is_some_and(|rest| {
        let rest = rest.strip_suffix("_hurt").unwrap_or(rest);
        FIRES.contains(&rest.strip_suffix("_sound").unwrap_or(rest))
    });
    fire && ["Start", "Enable", "PlaySound"]
        .iter()
        .any(|word| word.eq_ignore_ascii_case(input))
}

unsafe fn call_off(base: usize) -> usize {
    let mut count = 0;
    let mut event = unsafe { *((base + EVENTS + NEXT) as *const Ptr) };
    for _ in 0..MOST {
        if event.is_null() {
            break;
        }
        unsafe {
            let target = event.byte_add(TARGET).cast::<Text>();
            let input = *event.byte_add(INPUT).cast::<Text>();
            if !(*target).is_null()
                && !input.is_null()
                && lights(CStr::from_ptr(*target), CStr::from_ptr(input))
            {
                *target = null();
                count += 1;
            }
            event = *event.byte_add(NEXT).cast::<Ptr>();
        }
    }
    count
}

unsafe extern "thiscall" fn stop(this: Ptr, data: *mut Ptr) {
    let original: Input = unsafe { std::mem::transmute(STOP_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(this, data) };
    if !session::coop_active() || unsafe { player::name(this) } != VALVE_SHUT {
        return;
    }
    if let Some(base) = player::server() {
        let count = unsafe { call_off(base) };
        log(&format!("flames: the valve is shut, {count} called off"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_lights_the_fire_is_called_off() {
        assert!(lights(c"furn_particle_4", c"Start"));
        assert!(lights(c"Furn_Particle_3_hurt", c"Enable"));
        assert!(lights(c"furn_particle_4_sound", c"PlaySound"));
        assert!(!lights(c"furn_particle_4", c"Stop"));
        assert!(!lights(c"furn_particle_pipe_2", c"Start"));
        assert!(!lights(c"furn_particle_dust", c"Start"));
        assert!(!lights(c"nextmap", c"Enable"));
    }
}
