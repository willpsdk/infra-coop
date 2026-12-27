use crate::{Factory, Ptr, Text, callbacks, checkpoint, console, online, room};
use std::ffi::CStr;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

// ConCommand layout for the 32-bit VEngineCvar007 interface in INFRA 6905.
#[repr(C)]
struct Command {
    methods: Ptr,
    next: Ptr,
    registered: u8,
    name: Text,
    help: Text,
    flags: i32,
    invoke: extern "C" fn(Ptr),
    completion: Ptr,
    mode: u8,
}

const _: () = assert!(size_of::<Command>() == 36);
type Find = unsafe extern "thiscall" fn(Ptr, Text) -> Ptr;
type Change = unsafe extern "thiscall" fn(Ptr, *mut Command);
type SetStr = unsafe extern "thiscall" fn(Ptr, Text);

// Co-op and network defaults previously written to infra/cfg/autoexec.cfg.
const COOP_CVARS: &[(&CStr, &CStr)] = &[
    (c"sv_lan", c"1"),
    // Send packets through Steam to a host that was found through a room.
    (c"net_steamcnx_enabled", c"2"),
    (c"cm_is_current_community_map_coop", c"1"),
    (c"rate", c"786432"),
    (c"cl_updaterate", c"66"),
    (c"cl_cmdrate", c"66"),
    (c"cl_interp_ratio", c"2"),
    (c"cl_interp", c"0.031"),
    (c"cl_smooth", c"1"),
    (c"cl_lagcompensation", c"1"),
    (c"sv_maxupdaterate", c"66"),
    (c"sv_minupdaterate", c"20"),
    (c"sv_maxcmdrate", c"66"),
    (c"sv_maxrate", c"0"),
    (c"sv_minrate", c"30000"),
    // Notice a lost guest sooner than the stock 65 seconds.
    (c"sv_timeout", c"20"),
    // Phone calls caption each line once per player, in the same instant. A gap
    // between equal captions, even of 0 seconds, leaves the second one without.
    (c"cc_norepeat", c"-1"),
];

struct Registration {
    cvar: Ptr,
    commands: [Command; 11],
}

// Source retains the command pointer until UnregisterConCommand on unload.
static REGISTERED: AtomicPtr<Registration> = AtomicPtr::new(ptr::null_mut());

pub(crate) unsafe fn method(object: Ptr, index: usize) -> Ptr {
    unsafe { *(*object.cast::<*mut Ptr>()).add(index) }
}

fn command(
    methods: Ptr,
    name: &'static CStr,
    help: &'static CStr,
    invoke: extern "C" fn(Ptr),
) -> Command {
    Command {
        methods,
        next: ptr::null_mut(),
        registered: 0,
        name: name.as_ptr(),
        help: help.as_ptr(),
        flags: 1 << 19, // FCVAR_RELEASE
        invoke,
        completion: ptr::null_mut(),
        mode: 2, // CCommand callback
    }
}

fn commands(methods: Ptr) -> [Command; 11] {
    [
        command(
            methods,
            c"mp_status",
            c"Show the co-op session",
            callbacks::status,
        ),
        command(
            methods,
            c"mp_save",
            c"Save the co-op game as its autosave",
            checkpoint::save,
        ),
        command(
            methods,
            c"mp_load",
            c"Load the last co-op save",
            checkpoint::load,
        ),
        command(
            methods,
            c"mp_create",
            c"Create a co-op room",
            room::create_command,
        ),
        command(
            methods,
            c"mp_join",
            c"Join a co-op room by its code",
            room::join_command,
        ),
        command(
            methods,
            c"mp_leave",
            c"Leave the co-op room",
            room::leave_command,
        ),
        command(
            methods,
            c"mp_room",
            c"Show the co-op room",
            room::show_command,
        ),
        command(
            methods,
            c"mp_net_epic",
            c"Play co-op through Epic Online Services",
            online::epic_command,
        ),
        command(
            methods,
            c"mp_net_steam",
            c"Play co-op through Steam",
            online::steam_command,
        ),
        command(
            methods,
            c"tp",
            c"Go to another player: tp <part of their name>",
            crate::patch::talk::go::command,
        ),
        command(
            methods,
            c"summon",
            c"Bring another player to you: summon <part of their name>",
            crate::patch::talk::go::summon,
        ),
    ]
}

pub unsafe fn register(engine: Factory) -> bool {
    let cvar = unsafe { engine(c"VEngineCvar007".as_ptr(), ptr::null_mut()) };
    if cvar.is_null() {
        console::log("VEngineCvar007 unavailable");
        return false;
    }
    unsafe {
        let find: Find = std::mem::transmute(method(cvar, 13));
        let template = find(cvar, c"listdemo".as_ptr());
        if template.is_null() {
            return false;
        }
        let commands = commands(*template.cast::<Ptr>());
        if commands.iter().any(|cmd| !find(cvar, cmd.name).is_null()) {
            return false;
        }
        let mut entry = Box::new(Registration { cvar, commands });
        let add: Change = std::mem::transmute(method(cvar, 9));
        for cmd in &mut entry.commands {
            add(cvar, cmd);
        }
        REGISTERED.store(Box::into_raw(entry), Ordering::Release);
    }
    true
}

pub fn apply_convars() -> (usize, usize) {
    let registration = REGISTERED.load(Ordering::Acquire);
    if registration.is_null() {
        return (0, COOP_CVARS.len());
    }
    let cvar = unsafe { (*registration).cvar };
    let find_var: Find = unsafe { std::mem::transmute(method(cvar, 16)) };
    let mut applied = 0;
    let mut missing = 0;
    for &(name, value) in COOP_CVARS {
        let var = unsafe { find_var(cvar, name.as_ptr()) };
        if var.is_null() {
            missing += 1;
            continue;
        }
        let set_value: SetStr = unsafe { std::mem::transmute(method(var, 14)) };
        unsafe { set_value(var, value.as_ptr()) };
        applied += 1;
    }
    (applied, missing)
}

pub(crate) fn spare_memory() {
    if number(c"mat_picmip").is_some_and(|picmip| picmip < 1.0) {
        set(c"mat_picmip", c"1");
    }
}

fn set(name: &CStr, value: &CStr) {
    let registration = REGISTERED.load(Ordering::Acquire);
    if registration.is_null() {
        return;
    }
    let cvar = unsafe { (*registration).cvar };
    let find_var: Find = unsafe { std::mem::transmute(method(cvar, 16)) };
    let var = unsafe { find_var(cvar, name.as_ptr()) };
    if !var.is_null() {
        let set_value: SetStr = unsafe { std::mem::transmute(method(var, 14)) };
        unsafe { set_value(var, value.as_ptr()) };
    }
}

pub fn unregister() {
    let registration = REGISTERED.swap(ptr::null_mut(), Ordering::Acquire);
    if !registration.is_null() {
        unsafe {
            let mut entry = Box::from_raw(registration);
            let remove: Change = std::mem::transmute(method(entry.cvar, 10));
            for cmd in entry.commands.iter_mut().rev() {
                remove(entry.cvar, cmd);
            }
        }
    }
}

// A console variable's number.
pub(crate) fn number(name: &CStr) -> Option<f32> {
    let registration = REGISTERED.load(Ordering::Acquire);
    if registration.is_null() {
        return None;
    }
    let cvar = unsafe { (*registration).cvar };
    let find_var: Find = unsafe { std::mem::transmute(method(cvar, 16)) };
    let var = unsafe { find_var(cvar, name.as_ptr()) };
    // The value lives in the variable's parent, which is usually itself.
    (!var.is_null()).then(|| unsafe {
        *(*var.byte_add(0x1C).cast::<Ptr>())
            .byte_add(0x2C)
            .cast::<f32>()
    })
}
