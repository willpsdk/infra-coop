use super::{CLIENT_COUNT, Edit, RESTORED};
use crate::patch::player::PLAYERS;
use crate::{Ptr, command::method, console::log};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const END: usize = 0x0013_1430;
const FILTER: usize = 0x0065_6108;
const IN_MESSAGE: usize = 0x0065_6118;
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static REPORTED: AtomicBool = AtomicBool::new(false);

type MessageEnd = unsafe extern "thiscall" fn(Ptr);
type Flag = unsafe extern "thiscall" fn(Ptr) -> bool;
type Count = unsafe extern "thiscall" fn(Ptr) -> i32;
type Index = unsafe extern "thiscall" fn(Ptr, i32) -> i32;

pub(super) const MESSAGE_END: Edit = Edit::hook(
    0x0035_379C,
    END,
    || message_end as *const () as usize,
    &ORIGINAL,
);

pub(super) fn reset_report() {
    REPORTED.store(false, Ordering::Relaxed);
}

// Build 6905 borrows IRecipientFilter until MessageEnd and then clears it.
// The engine never owns or deletes this temporary filter.
#[repr(C)]
struct Methods {
    destructor: usize,
    reliable: Flag,
    init: Flag,
    count: Count,
    index: Index,
}

#[repr(C)]
struct Recipients {
    methods: &'static Methods,
    reliable: bool,
    count: usize,
    slots: [i32; PLAYERS],
}

unsafe extern "thiscall" fn reliable(this: Ptr) -> bool {
    unsafe { (*this.cast::<Recipients>()).reliable }
}

unsafe extern "thiscall" fn count(this: Ptr) -> i32 {
    unsafe { (*this.cast::<Recipients>()).count as i32 }
}

extern "thiscall" fn not_init(_: Ptr) -> bool {
    false
}

unsafe extern "thiscall" fn index(this: Ptr, i: i32) -> i32 {
    unsafe { (*this.cast::<Recipients>()).slots[i as usize] }
}

static METHODS: Methods = Methods {
    destructor: 0,
    reliable,
    init: not_init,
    count,
    index,
};

// The players in the filter who have a client, if that leaves someone out.
unsafe fn without_absent(filter: Ptr, clients: i32) -> Option<Recipients> {
    let init: Flag = unsafe { std::mem::transmute(method(filter, 2)) };
    if unsafe { init(filter) } {
        return None;
    }

    let size: Count = unsafe { std::mem::transmute(method(filter, 3)) };
    let index: Index = unsafe { std::mem::transmute(method(filter, 4)) };
    let (mut slots, mut count, mut absent) = ([0; PLAYERS], 0, false);
    for i in 0..unsafe { size(filter) } {
        let slot = unsafe { index(filter, i) };
        if !(1..=PLAYERS as i32).contains(&slot) {
            return None;
        }
        if slot > clients {
            absent = true;
        } else {
            *slots.get_mut(count)? = slot;
            count += 1;
        }
    }

    let flag: Flag = unsafe { std::mem::transmute(method(filter, 1)) };
    absent.then(|| Recipients {
        methods: &METHODS,
        reliable: unsafe { flag(filter) },
        count,
        slots,
    })
}

unsafe extern "thiscall" fn message_end(engine: Ptr) {
    let addr = ORIGINAL.load(Ordering::Acquire);
    let original: MessageEnd = unsafe { std::mem::transmute(addr) };
    let base = addr - END;
    let clients = unsafe { *((base + CLIENT_COUNT) as *const i32) };
    if !RESTORED.load(Ordering::Acquire)
        || clients >= PLAYERS as i32
        || unsafe { *((base + IN_MESSAGE) as *const u8) } == 0
    {
        return unsafe { original(engine) };
    }

    let current = (base + FILTER) as *mut Ptr;
    let filter = unsafe { *current };
    if !filter.is_null()
        && let Some(mut recipients) = unsafe { without_absent(filter, clients) }
    {
        let temporary = (&raw mut recipients).cast();
        unsafe {
            *current = temporary;
            original(engine);
            if *current == temporary {
                *current = filter;
            }
        }
        if !REPORTED.swap(true, Ordering::Relaxed) {
            log("checkpoint: excluded absent guests from message recipients");
        }
        return;
    }
    unsafe { original(engine) };
}
