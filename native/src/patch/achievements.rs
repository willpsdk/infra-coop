use super::Edit;
use crate::command::{method, number};
use crate::{Ptr, Text, patch::restore::retry::is_guest, session};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const ALLOWED: usize = 0x0000_2510;
const FRAMEWORK: usize = 0x0005_F240;
const SESSION: usize = 0x30 / 4;
const AWARD: usize = 0x0023_F8F0;

static CHEATED: AtomicBool = AtomicBool::new(false);
static ALLOWED_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static AWARD_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(super) const RULE: &[Edit] = &[Edit::hook(
    0x0003_CAC8,
    ALLOWED,
    || allowed as *const () as usize,
    &ALLOWED_ORIGINAL,
)];

pub(super) const SHARED: &[Edit] = &[Edit::call(
    0x0016_3769,
    AWARD,
    || award as *const () as usize,
    &AWARD_ORIGINAL,
)];

pub(super) fn frame() {
    if number(c"sv_cheats").is_some_and(|cheats| cheats != 0.0) {
        CHEATED.store(true, Ordering::Release);
    }
}

fn earned(coop: bool, has_session: bool, cheated: bool) -> bool {
    coop && !has_session && !cheated
}

unsafe extern "thiscall" fn allowed(this: Ptr, what: Ptr) -> bool {
    type Session = unsafe extern "thiscall" fn(Ptr) -> Ptr;
    type Allowed = unsafe extern "thiscall" fn(Ptr, Ptr) -> bool;
    let address = ALLOWED_ORIGINAL.load(Ordering::Acquire);
    unsafe {
        let framework = *((address - ALLOWED + FRAMEWORK) as *const Ptr);
        let has_session = framework.is_null() || {
            let session: Session = std::mem::transmute(method(framework, SESSION));
            !session(framework).is_null()
        };
        frame();
        let coop = session::coop_active() || is_guest();
        if earned(coop, has_session, CHEATED.load(Ordering::Acquire)) {
            return true;
        }
        let original: Allowed = std::mem::transmute(address);
        original(this, what)
    }
}

unsafe extern "C" fn award(name: Text, player: Ptr) {
    type Award = unsafe extern "C" fn(Text, Ptr);
    let original: Award = unsafe { std::mem::transmute(AWARD_ORIGINAL.load(Ordering::Acquire)) };
    let everyone = session::coop_active();
    unsafe {
        original(
            name,
            if everyone {
                std::ptr::null_mut()
            } else {
                player
            },
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_honest_coop_games_count_without_a_session() {
        assert!(earned(true, false, false));
        assert!(!earned(true, false, true));
        assert!(!earned(true, true, false));
        assert!(!earned(false, false, false));
    }
}
