//! A co-op room: a lobby for two on Steam or Epic, found through a short code. The host's
//! game and its connection live on their own, the room only introduces the two
//! players to each other and tells the guest when there is a game to join.

use crate::console::log;
use crate::epic;
use crate::online::{self, Call, Refusal, SteamId};
use crate::patch::{player, restore::retry};
use crate::steam;
use std::collections::hash_map::RandomState;
use std::ffi::CStr;
use std::hash::{BuildHasher, Hasher};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// Both players need a mod that speaks the same way.
const VERSION: &str = "1";
const KEY_VERSION: &CStr = c"infra_mp";
const KEY_CODE: &CStr = c"infra_mp_code";
const KEY_GAME: &CStr = c"infra_mp_game";
const KEY_HOST: &CStr = c"infra_mp_host";

// Two games on one account count as a single player, so both would wait for a
// partner who never comes.
const SAME_ACCOUNT: &str = "Both games are on the same account. Each player needs their own.";
const NO_SUCH_ROOM: &str = "There is no open room with that code.";
pub(crate) const CODE_LENGTH: usize = 6;
// No characters that are easy to mix up.
const LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

// Stands for the host's Steam account where the engine wants an address.
pub(crate) const HOST_ADDRESS: &str = "0.0.0.1:1";

static HOSTING: AtomicBool = AtomicBool::new(false);
static ROOM: Mutex<State> = Mutex::new(State {
    phase: Phase::Outside,
    problem: "",
    games: 0,
    serving: false,
    stopped: None,
});

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Outside,
    Creating(Call, String),
    Searching(Call, String),
    Joining(Call, String),
    Inside(Room),
}

#[derive(Debug, Clone, PartialEq)]
struct Room {
    lobby: SteamId,
    host: SteamId,
    me: SteamId,
    code: String,
    partner: Option<(SteamId, String)>,
    // The host's game, and the last one the guest was sent to.
    game: u32,
    joined: u32,
}

struct State {
    phase: Phase,
    problem: &'static str,
    // How many games this host has started.
    games: u32,
    serving: bool,
    stopped: Option<Instant>,
}

// What a guest has to do next.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Stay,
    Join,
    GoBack,
}

// A host without a map for this long has not just changed the level.
const STOPPED: Duration = Duration::from_secs(30);

// What the menu shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct View {
    pub busy: &'static str,
    pub problem: &'static str,
    pub room: Option<Lobby>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Lobby {
    pub code: String,
    pub hosting: bool,
    pub me: String,
    pub partner: Option<String>,
    pub playing: bool,
}

fn new_code() -> String {
    // The keys come from the system's random numbers.
    let mut number = RandomState::new().build_hasher().finish();
    let count = LETTERS.len() as u64;
    (0..CODE_LENGTH)
        .map(|_| {
            let letter = LETTERS[(number % count) as usize];
            number /= count;
            char::from(letter)
        })
        .collect()
}

pub(crate) fn letter(typed: char) -> Option<char> {
    let typed = typed.to_ascii_uppercase();
    (typed.is_ascii() && LETTERS.contains(&(typed as u8))).then_some(typed)
}

// A code as someone might have typed or copied it.
pub(crate) fn tidy_code(text: &str) -> String {
    text.chars().filter_map(letter).take(CODE_LENGTH).collect()
}

pub(crate) fn hosting() -> bool {
    HOSTING.load(Ordering::Acquire)
}

impl State {
    fn set(&mut self, phase: Phase) {
        let hosting = matches!(&phase, Phase::Inside(room) if room.host == room.me);
        HOSTING.store(hosting, Ordering::Release);
        self.phase = phase;
    }

    fn fail(&mut self, problem: &'static str) {
        log(&format!("room: {problem}"));
        self.problem = problem;
        self.set(Phase::Outside);
    }

    fn leave(&mut self) {
        if let Phase::Inside(room) = &self.phase {
            online::leave_lobby(room.lobby);
            log("room: left");
        }
        self.problem = "";
        self.set(Phase::Outside);
    }

    fn enter(&mut self, lobby: SteamId, code: String) {
        let (Some(me), Some(host)) = (online::me(), online::owner(lobby)) else {
            online::leave_lobby(lobby);
            return self.fail(online::no_answer());
        };
        self.problem = "";
        self.set(Phase::Inside(Room {
            lobby,
            host,
            me,
            code,
            partner: None,
            game: 0,
            joined: 0,
        }));
    }

    fn announce(&self) {
        if let Phase::Inside(room) = &self.phase
            && room.host == room.me
        {
            let game = if self.serving { self.games } else { 0 };
            online::set_data(room.lobby, KEY_GAME, &game.to_string());
        }
    }

    // The host has ended the game without going back to the menu.
    fn notice_end(&mut self) {
        if self.serving && self.stopped.is_some_and(|at| at.elapsed() > STOPPED) {
            self.serving = false;
            self.announce();
        }
    }

    fn step(&mut self) -> Step {
        self.notice_end();
        match self.phase.clone() {
            Phase::Outside => {}
            Phase::Creating(call, code) => match online::created(call) {
                None => {}
                Some(Err(_)) => self.fail(online::not_created()),
                Some(Ok(lobby)) => {
                    online::set_data(lobby, KEY_VERSION, VERSION);
                    online::set_data(lobby, KEY_CODE, &code);
                    if let Some(me) = online::me() {
                        online::set_data(lobby, KEY_HOST, &me.to_string());
                    }
                    self.enter(lobby, code);
                    self.announce();
                    log("room: created");
                }
            },
            Phase::Searching(call, code) => match steam::found(call) {
                None => {}
                Some(Err(())) => self.fail(online::no_answer()),
                Some(Ok(count)) => match (count > 0).then(|| steam::found_lobby(0)).flatten() {
                    None => self.fail(NO_SUCH_ROOM),
                    Some(lobby) if steam::data(lobby, KEY_VERSION) != VERSION => {
                        self.fail("Your partner has a different version of the co-op mod.");
                    }
                    Some(lobby) if is_my_own(lobby) => self.fail(SAME_ACCOUNT),
                    Some(lobby) => match steam::join_lobby(lobby) {
                        Some(call) => self.set(Phase::Joining(call, code)),
                        None => self.fail(online::no_answer()),
                    },
                },
            },
            Phase::Joining(call, code) => match entered(call) {
                None => {}
                Some(Err(Refusal::Missing)) => self.fail(NO_SUCH_ROOM),
                Some(Err(Refusal::SameAccount)) => self.fail(SAME_ACCOUNT),
                Some(Err(Refusal::Failed)) => self.fail("That room is full or has just closed."),
                // Leaving here would also take the other game out of the room.
                Some(Ok(lobby)) if is_my_own(lobby) => self.fail(SAME_ACCOUNT),
                Some(Ok(lobby)) => {
                    log("room: joined");
                    self.enter(lobby, code);
                }
            },
            Phase::Inside(mut room) => {
                let members = online::members(room.lobby);
                if room.host != room.me && !members.contains(&room.host) {
                    self.leave();
                    self.fail("The host has closed the room.");
                    return Step::GoBack;
                }
                let partner = members.into_iter().find(|&id| id != room.me);
                if room.partner.as_ref().map(|(id, _)| *id) != partner {
                    log(if partner.is_some() {
                        "room: your partner is here"
                    } else {
                        "room: your partner has left"
                    });
                }
                room.partner = partner.map(|id| (id, online::name(id)));
                let before = room.game;
                room.game = online::data(room.lobby, KEY_GAME).parse().unwrap_or(0);
                let next = match room.game {
                    _ if room.host == room.me => Step::Stay,
                    0 if before != 0 => Step::GoBack,
                    0 => Step::Stay,
                    game if game != room.joined => Step::Join,
                    _ => Step::Stay,
                };
                if next == Step::Join {
                    room.joined = room.game;
                }
                self.set(Phase::Inside(room));
                return next;
            }
        }
        Step::Stay
    }
}

fn with<T>(run: impl FnOnce(&mut State) -> T) -> Option<T> {
    ROOM.lock().ok().map(|mut state| run(&mut state))
}

pub(crate) fn create() {
    with(|state| {
        if state.phase != Phase::Outside {
            return;
        }
        let code = new_code();
        match online::available()
            .then(|| online::create_lobby(&code))
            .flatten()
        {
            Some(call) => {
                state.problem = "";
                state.set(Phase::Creating(call, code));
            }
            None => state.fail(online::why_unavailable()),
        }
    });
}

pub(crate) fn join(code: &str) {
    let code = tidy_code(code);
    with(|state| {
        if state.phase != Phase::Outside {
            return;
        }
        if code.len() != CODE_LENGTH {
            return state.fail("A room code has six letters and numbers.");
        }
        if !online::available() {
            return state.fail(online::why_unavailable());
        }
        // Epic goes straight to a room, Steam has to look for it first.
        let next = if online::epic() {
            epic::join_lobby(&code).map(|call| Phase::Joining(call, code))
        } else {
            steam::find_lobby(KEY_CODE, &code).map(|call| Phase::Searching(call, code))
        };
        match next {
            Some(next) => {
                state.problem = "";
                state.set(next);
            }
            None => state.fail(online::no_answer()),
        }
    });
}

pub(crate) fn leave() {
    with(State::leave);
}

pub(crate) fn forget_problem() {
    with(|state| state.problem = "");
}

// The guest goes back into the game after leaving it.
pub(crate) fn rejoin() {
    let playing = with(|state| matches!(&state.phase, Phase::Inside(room) if room.game != 0));
    if playing == Some(true) {
        retry::connect(HOST_ADDRESS);
    }
}

// A map is loading on this computer, for two players or for one.
pub(crate) fn map_started(two: bool) {
    with(|state| {
        state.stopped = None;
        if !two {
            state.serving = false;
            state.announce();
        }
    });
}

// Only now can the guest come. A host who is still loading lets them wait at the
// door, and then takes the second knock for a new player.
pub(crate) fn host_is_in(two: bool) {
    with(|state| {
        if two && !state.serving {
            state.games += 1;
            state.serving = true;
            state.announce();
        }
    });
}

// Someone in this player's room who is not in the game yet, but about to be.
pub(crate) fn guest_is_coming() -> bool {
    hosting() && has_partner() && with(|state| !state.serving) == Some(true)
}

pub(crate) fn has_partner() -> bool {
    with(|state| matches!(&state.phase, Phase::Inside(room) if room.partner.is_some()))
        == Some(true)
}

pub(crate) fn map_ended() {
    with(|state| state.stopped = Some(Instant::now()));
}

// The host's account, while in someone else's room.
pub(crate) fn host_to_join() -> Option<SteamId> {
    with(|state| match &state.phase {
        Phase::Inside(room) if room.host != room.me => Some(room.host),
        _ => None,
    })
    .flatten()
}

// Only the two people in the room may send each other packets.
pub(crate) fn is_member(id: SteamId) -> bool {
    let lobby = with(|state| match &state.phase {
        Phase::Inside(room) => Some(room.lobby),
        _ => None,
    });
    id != 0
        && lobby
            .flatten()
            .is_some_and(|lobby| online::members(lobby).contains(&id))
}

pub(crate) fn view() -> View {
    with(|state| {
        let mut view = View {
            problem: state.problem,
            ..View::default()
        };
        match &state.phase {
            Phase::Outside => {}
            Phase::Creating(..) => view.busy = "Creating a room...",
            Phase::Searching(..) => view.busy = "Looking for the room...",
            Phase::Joining(..) => view.busy = "Joining the room...",
            Phase::Inside(room) => {
                view.room = Some(Lobby {
                    code: room.code.clone(),
                    hosting: room.host == room.me,
                    me: online::name(room.me),
                    partner: room.partner.as_ref().map(|(_, name)| name.clone()),
                    playing: room.game != 0,
                });
            }
        }
        view
    })
    .unwrap_or_default()
}

// Whether the room was made on the account that is signed in here.
fn is_my_own(lobby: SteamId) -> bool {
    online::me().is_some_and(|me| online::data(lobby, KEY_HOST) == me.to_string())
}

fn entered(call: Call) -> Option<Result<SteamId, Refusal>> {
    if online::epic() {
        epic::entered(call)
    } else {
        steam::entered(call).map(|answer| answer.map_err(|()| Refusal::Failed))
    }
}

// Called a few times a second on the main thread.
pub(crate) fn tick() {
    online::tick();
    match with(State::step) {
        Some(Step::Join) => {
            log("room: the host has started, joining");
            retry::connect(HOST_ADDRESS);
        }
        // Otherwise the engine would go on calling a host who is not there.
        Some(Step::GoBack) if retry::connected_to(HOST_ADDRESS) => {
            log("room: the game is over, back to the menu");
            player::queue(c"disconnect;map_background main_menu\n");
        }
        _ => {}
    }
}

pub(crate) extern "C" fn create_command(_: crate::Ptr) {
    create();
}

pub(crate) extern "C" fn join_command(args: crate::Ptr) {
    match unsafe { crate::checkpoint::argument(args, 1) } {
        Some(code) => join(&code),
        None => log("mp_join <code>: join a co-op room"),
    }
}

pub(crate) extern "C" fn leave_command(_: crate::Ptr) {
    leave();
}

pub(crate) extern "C" fn show_command(_: crate::Ptr) {
    let service = if online::epic() { "Epic" } else { "Steam" };
    log(&format!("room: on {service}"));
    log(&format!("room: {:?}", view()));
    player::queue(c"net_steamcnx_status\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_survive_being_typed_and_copied() {
        for _ in 0..200 {
            let code = new_code();
            assert_eq!(code.len(), CODE_LENGTH);
            assert_eq!(tidy_code(&code), code);
            assert_eq!(tidy_code(&format!("  {}\r\n", code.to_lowercase())), code);
        }
        assert_ne!(new_code(), new_code());
        assert_eq!(tidy_code("ab-cd 23 and more"), "ABCD23");
        assert_eq!(tidy_code("0O1Iлюб"), "");
    }
}
