use crate::console::{log, module_loaded};
use crate::patch::{computer, player, radio};
use crate::session::{SESSION, Session};
use crate::{CStr, Factory, Ptr, Text, c_char, ptr};

const CONTINUE: i32 = 0;
// The command is dealt with, so nobody else needs to see it.
const STOP: i32 = 2;

fn update(f: impl FnOnce(&mut Session) -> Option<String>) {
    let message = SESSION
        .lock()
        .ok()
        .and_then(|mut slot| slot.as_mut().and_then(f));
    // Console output can re-enter engine code. Never hold the lock here.
    if let Some(text) = message {
        log(&text);
    }
}

unsafe fn text(ptr: Text) -> String {
    if ptr.is_null() {
        "<null>".into()
    } else {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}

fn flag(value: bool) -> &'static str {
    if value { "y" } else { "n" }
}

pub unsafe extern "thiscall" fn load(
    _: Ptr,
    engine: Option<Factory>,
    game: Option<Factory>,
) -> bool {
    let (Some(engine), Some(game)) = (engine, game) else {
        return false;
    };
    let server = unsafe { engine(c"VEngineServer022".as_ptr(), ptr::null_mut()) };
    let rules = unsafe { game(c"ServerGameDLL005".as_ptr(), ptr::null_mut()) };
    let clients = unsafe { game(c"ServerGameClients004".as_ptr(), ptr::null_mut()) };
    if server.is_null() || rules.is_null() {
        log("load failed: expected VEngineServer022 and ServerGameDLL005");
        return false;
    }
    let Ok(mut slot) = SESSION.lock() else {
        return false;
    };
    if slot.is_some() {
        return false;
    }
    let mut session = Session::default();
    let modules = format!(
        "engine:{} server:{} client:{}",
        flag(module_loaded(c"engine.dll")),
        flag(module_loaded(c"server.dll")),
        flag(module_loaded(c"client.dll")),
    );
    let banner = session.stamp(&format!(
        "loaded 0.1.6 (VEngineServer022, ServerGameDLL005, ServerGameClients004:{}) modules=[{modules}]",
        flag(!clients.is_null()),
    ));
    *slot = Some(session);
    drop(slot);
    if !unsafe { crate::command::register(engine) } {
        log("could not register co-op commands");
        unload(ptr::null_mut());
        return false;
    }
    log(&banner);
    let patch_report = crate::patch::apply_all();
    update(|s| Some(s.stamp(&patch_report)));
    crate::patch::badge::prepare();
    let (applied, missing) = crate::command::apply_convars();
    update(|s| Some(s.stamp(&format!("convars: set={applied} missing={missing}"))));
    crate::patch::restore::retry::watch();
    true
}

pub extern "thiscall" fn unload(_: Ptr) {
    crate::patch::talk::stop();
    crate::patch::badge::stop();
    crate::room::leave();
    crate::online::stop();
    crate::patch::restore::retry::stop();
    crate::patch::restore::clear();
    crate::command::unregister();
    let reverted = crate::patch::revert_all();
    let msg = SESSION.lock().ok().and_then(|mut slot| {
        slot.take()
            .map(|mut s| s.stamp(&format!("unload patches_reverted={reverted}")))
    });
    log(msg.as_deref().unwrap_or("unloaded"));
}

pub extern "thiscall" fn description(_: Ptr) -> Text {
    c"INFRA Multiplayer 0.1.6 (Rust)".as_ptr()
}

pub unsafe extern "thiscall" fn level_init(_: Ptr, map: Text) {
    if !map.is_null() {
        let restored = crate::checkpoint::level_init();
        crate::patch::team::begin(restored);
        crate::patch::held::begin();
        radio::begin();
        crate::patch::menu::begin();
        crate::patch::reading::begin();
        crate::patch::cameras::begin();
        crate::patch::story::begin();
        let (applied, missing) = crate::command::apply_convars();
        let name = unsafe { text(map) };
        crate::patch::spawns::begin(&name);
        update(|s| {
            s.level(name);
            let status = s.status();
            Some(s.stamp(&format!(
                "level_init {status} convars={applied}/{}",
                applied + missing
            )))
        });
    }
}

pub extern "thiscall" fn server_activate(_: Ptr, _: Ptr, edicts: i32, max: i32) {
    crate::patch::restore::activate(max);
    let coop = crate::session::is_coop(max);
    crate::checkpoint::allow(coop);
    crate::patch::wait::begin(coop);
    crate::room::map_started(coop);
    update(|s| {
        s.capacity = max;
        s.reset_frame_probe();
        let status = s.status();
        Some(s.stamp(&format!("server_activate edicts={edicts} {status}")))
    });
}

pub extern "thiscall" fn level_shutdown(_: Ptr) {
    crate::patch::wait::level_over();
    crate::patch::restore::clear();
    crate::patch::restore::local_shutdown();
    crate::room::map_ended();
    update(|s| {
        let prev = if s.map.is_empty() {
            "pending".into()
        } else {
            s.map.clone()
        };
        s.level(String::new());
        Some(s.stamp(&format!("level_shutdown prev={prev}")))
    });
}

fn player_event(tag: &str, entity: Ptr, joined: bool, extra: &str) {
    update(|s| {
        let changed = s.player(entity as usize, joined);
        let status = s.status();
        let id = entity as usize;
        let detail = if extra.is_empty() {
            format!("{tag} edict=0x{id:x} changed={changed} {status}")
        } else {
            format!("{tag} edict=0x{id:x} {extra} changed={changed} {status}")
        };
        Some(s.stamp(&detail))
    });
}

pub extern "thiscall" fn active(_: Ptr, entity: Ptr) {
    player_event("client_active", entity, true, "");
    crate::patch::wait::loaded(entity);
}

pub extern "thiscall" fn fully_connected(_: Ptr, entity: Ptr) {
    player_event("client_fully_connect", entity, true, "");
    crate::patch::wait::is_in(entity);
    if unsafe { crate::patch::player::slot_of(entity) } == crate::patch::player::HOST {
        crate::room::host_is_in(crate::session::coop_active());
    }
}

pub unsafe extern "thiscall" fn put_in_server(_: Ptr, entity: Ptr, name: Text) {
    let who = unsafe { text(name) };
    player_event("client_put_in_server", entity, true, &format!("name={who}"));
}

pub extern "thiscall" fn disconnect(_: Ptr, entity: Ptr) {
    crate::patch::wait::left(entity);
    player_event("client_disconnect", entity, false, "");
}

pub extern "C" fn status(_: Ptr) {
    update(|s| {
        let status = s.status();
        Some(s.stamp(&format!("status {status} {}", crate::patch::summary())))
    });
}

pub extern "thiscall" fn client_command(_: Ptr, entity: Ptr, args: Ptr) -> i32 {
    let Some(command) = (unsafe { crate::checkpoint::argument(args, 0) }) else {
        return CONTINUE;
    };
    let is = |name: &CStr| command.as_bytes() == name.to_bytes();
    if !is(radio::COMMAND) && !is(computer::COMMAND) {
        return CONTINUE;
    }
    unsafe {
        let slot = player::slot_of(entity);
        if slot == 0 {
            return STOP;
        }
        if is(radio::COMMAND) {
            radio::press(slot);
        } else if let Some(name) = crate::checkpoint::argument(args, 1) {
            computer::press(slot, &name);
        }
    }
    STOP
}

pub extern "thiscall" fn pause(_: Ptr) {
    update(|s| {
        s.paused = true;
        Some(s.stamp("pause"))
    });
}

pub extern "thiscall" fn resume(_: Ptr) {
    update(|s| {
        s.paused = false;
        Some(s.stamp("resume"))
    });
}

pub unsafe extern "thiscall" fn connect(
    _: Ptr,
    _: *mut bool,
    entity: Ptr,
    name: Text,
    address: Text,
    _: *mut c_char,
    _: i32,
) -> i32 {
    let who = unsafe { text(name) };
    let addr = unsafe { text(address) };
    if addr == "loopback" {
        crate::patch::restore::connected();
    }
    crate::patch::wait::knocks(entity);
    let id = entity as usize;
    update(|s| {
        Some(s.stamp(&format!(
            "client_connect edict=0x{id:x} name={who} addr={addr}"
        )))
    });
    CONTINUE
}

pub extern "thiscall" fn validated(_: Ptr, _: Text, _: Text) -> i32 {
    CONTINUE
}
pub extern "thiscall" fn query_finished(_: Ptr, _: i32, _: Ptr, _: i32, _: Text, _: Text) {}
pub extern "thiscall" fn game_frame(_: Ptr, simulating: bool) {
    update(|s| s.note_frame(simulating));
    crate::patch::wait::frame();
    crate::patch::talk::tell();
    if simulating {
        crate::patch::team::frame();
        crate::patch::held::frame();
        crate::patch::story::frame();
    }
}
pub extern "thiscall" fn command_client(_: Ptr, _: i32) {}
pub extern "thiscall" fn ignore(_: Ptr, _: Ptr) {}
