//! The threads that do the work, so that the game never waits for sound: one
//! follows it through the map, one plays it, and one listens to the microphone.

use super::dsp::RATE;
use super::hulls::Vec3;
use super::map::{Map, Models, Stand};
use super::mixer::Layout;
use super::mouth::{Mouth, Said};
use super::sound::{Player, Recorder};
use super::stage::{Shared, Stage, Surveyor, lock};
use super::tail::BLOCK;
use super::trace::{Mover, Scene};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// How often sound is followed anew while somebody speaks, and otherwise.
const OFTEN: Duration = Duration::from_millis(96);
const SELDOM: Duration = Duration::from_millis(400);
const EFFORT: Duration = Duration::from_millis(22);
const LINES: usize = 60_000;
// Blocks of silence after which nobody is taken to be speaking.
const QUIET: u32 = 280;
const RETRY: Duration = Duration::from_secs(2);
// How late one's own voice is when it comes back as an echo: what the
// microphone, the cleaner and the player each hold.
const BEHIND: u32 = 3300;

/// Something in the map that can move: a model or a part of the map, by the
/// name that the game has for it.
#[derive(Clone, Debug)]
pub(crate) struct Thing {
    pub model: Arc<str>,
    pub origin: Vec3,
    pub angles: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Level {
    pub name: String,
    pub folders: Vec<PathBuf>,
}

/// What the game wants of the threads.
#[derive(Clone, Default)]
pub(crate) struct Wishes {
    // Whether there is anybody to talk to.
    pub on: bool,
    pub level: Option<Level>,
    pub things: Vec<Thing>,
    // The id of the microphone to listen to, empty for Windows' own choice, and
    // whether its sound is packed by somebody else.
    pub microphone: Option<String>,
    pub plain: bool,
}

#[derive(Default)]
struct Common {
    shared: Shared,
    wishes: std::sync::Mutex<Wishes>,
    said: std::sync::Mutex<Vec<Said>>,
    over: AtomicBool,
}

pub(crate) struct Crew {
    common: Arc<Common>,
    threads: Vec<JoinHandle<()>>,
}

impl Crew {
    pub fn start() -> Self {
        let common = Arc::new(Common::default());
        let run = |work: fn(&Common), name: &str| {
            let common = common.clone();
            thread::Builder::new()
                .name(format!("infra_mp {name}"))
                .spawn(move || {
                    no_tiny_numbers();
                    work(&common);
                })
                .ok()
        };
        let threads = [
            run(follow, "echo"),
            run(play, "sound"),
            run(listen, "voice"),
        ];
        Self {
            common: common.clone(),
            threads: threads.into_iter().flatten().collect(),
        }
    }

    pub fn shared(&self) -> &Shared {
        &self.common.shared
    }

    pub fn wish(&self, change: impl FnOnce(&mut Wishes)) {
        change(&mut lock(&self.common.wishes));
    }

    // What was said since it was last asked for.
    pub fn said(&self) -> Vec<Said> {
        std::mem::take(&mut *lock(&self.common.said))
    }
}

// Not one of them may still run when the code goes away.
impl Drop for Crew {
    fn drop(&mut self) {
        self.common.over.store(true, Ordering::Release);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Common {
    fn over(&self) -> bool {
        self.over.load(Ordering::Acquire)
    }

    fn on(&self) -> bool {
        lock(&self.wishes).on
    }
}

// Sound that has died away becomes numbers so small that the processor takes
// a hundred times as long for each. They are as good as nothing.
fn no_tiny_numbers() {
    let mut control = 0u32;
    unsafe {
        std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut control, options(nostack));
        control |= 0x8040;
        std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const control, options(nostack));
    }
}

fn priority(level: i32) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(thread: *mut std::ffi::c_void, level: i32) -> i32;
    }
    unsafe { SetThreadPriority(GetCurrentThread(), level) };
}

// For a thread that has time, below the game, which must not stutter for it.
pub(super) fn in_the_background() {
    priority(-1);
    no_tiny_numbers();
}

// How many more threads may follow sound. The game itself keeps two busy.
fn helpers() -> usize {
    let processors = thread::available_parallelism().map_or(1, usize::from);
    (processors / 4).min(4).saturating_sub(1)
}

fn follow(common: &Common) {
    in_the_background();
    let mut surveyor = Surveyor::new(helpers());
    let mut level = None;
    let mut models: Option<Models> = None;
    let mut map = Arc::new(Map::default());
    while !common.over() {
        let started = Instant::now();
        let wishes = lock(&common.wishes).clone();
        if wishes.level != level {
            level.clone_from(&wishes.level);
            *lock(&common.shared.scene) = None;
            // The old one goes first, there is not room for everything.
            map = Arc::new(Map::default());
            models = None;
            if let Some(level) = &level
                && let Some((new, all)) = Map::load(&level.name, level.folders.clone())
            {
                map = Arc::new(new);
                models = Some(all);
            }
        }
        if let Some(models) = models.as_mut().filter(|_| wishes.on) {
            let movers = movers(&map, models, &wishes.things);
            *lock(&common.shared.scene) = Some(Arc::new(Scene {
                map: map.clone(),
                movers,
            }));
        }
        if wishes.on {
            surveyor.survey(&common.shared, EFFORT, LINES);
        }
        let often = common.shared.quiet() < QUIET;
        let wait = if !wishes.on || !often { SELDOM } else { OFTEN };
        // Not in one go, for a new level or the end does not wait.
        while started.elapsed() < wait && !common.over() {
            thread::sleep(Duration::from_millis(8));
            if common.shared.quiet() < QUIET && started.elapsed() >= OFTEN && wishes.on {
                break;
            }
        }
    }
}

fn movers(map: &Map, models: &mut Models, things: &[Thing]) -> Vec<Mover> {
    let mut all = Vec::with_capacity(things.len());
    for thing in things {
        let pieces = match thing.model.strip_prefix('*') {
            // The first part is what stands still.
            Some(number) => number
                .parse::<usize>()
                .ok()
                .and_then(|number| map.parts.get(number.checked_sub(1)?).cloned()),
            None => Some(models.get(&thing.model)),
        };
        if let Some(pieces) = pieces.filter(|pieces| !pieces.is_empty()) {
            all.push(Mover::new(Stand::new(thing.origin, thing.angles), pieces));
        }
    }
    all
}

/// Where sound goes: to a device, or into a file for tests.
enum Out {
    Device(Player),
    File(Recording),
}

struct Recording {
    file: File,
    count: u32,
    next: Instant,
}

impl Recording {
    fn open(path: &str) -> Option<Self> {
        let mut file = File::create(path).ok()?;
        file.write_all(&heading(0)).ok()?;
        Some(Self {
            file,
            count: 0,
            next: Instant::now(),
        })
    }

    fn write(&mut self, samples: &[f32]) -> bool {
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|x| ((x.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes())
            .collect();
        self.count += bytes.len() as u32;
        // The length is put right each time, for nobody says when it ends.
        self.file.write_all(&bytes).is_ok()
            && self.file.seek(SeekFrom::Start(0)).is_ok()
            && self.file.write_all(&heading(self.count)).is_ok()
            && self.file.seek(SeekFrom::End(0)).is_ok()
    }
}

// Of a wave file with 16 bits for each ear.
fn heading(count: u32) -> Vec<u8> {
    let rate = RATE as u32;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + count).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    out.extend(rate.to_le_bytes());
    out.extend((rate * 4).to_le_bytes());
    out.extend(b"\x04\0\x10\0data");
    out.extend(count.to_le_bytes());
    out
}

// A file that takes the place of the speakers or of the microphone, so that the
// whole way can be tested without anybody hearing or saying anything.
fn stand_in(what: &str) -> Option<String> {
    std::env::var(format!("INFRA_MP_VOICE_{what}")).ok()
}

pub(crate) fn has_stand_in() -> bool {
    stand_in("IN").is_some()
}

// The game was started without sound, so nothing is to be heard of it. Nor
// does it listen to anybody.
pub(crate) fn is_silent() -> bool {
    std::env::args().any(|word| word.eq_ignore_ascii_case("-nosound"))
}

fn open_out() -> Option<Out> {
    if let Some(path) = stand_in("OUT") {
        return Recording::open(&path).map(Out::File);
    }
    if is_silent() {
        return None;
    }
    Player::open().map(Out::Device)
}

fn play(common: &Common) {
    priority(15);
    let block = Duration::from_secs_f64(BLOCK as f64 / RATE as f64);
    let mut out: Option<(Out, Stage)> = None;
    let mut tried: Option<Instant> = None;
    while !common.over() {
        if !common.on() {
            out = None;
            tried = None;
            thread::sleep(Duration::from_millis(50));
            continue;
        }
        let Some((device, stage)) = &mut out else {
            if tried.is_none_or(|at| at.elapsed() > RETRY) {
                tried = Some(Instant::now());
                out = open_out().map(|device| (device, Stage::new()));
            }
            thread::sleep(Duration::from_millis(20));
            continue;
        };
        let shared = &common.shared;
        let goes_on = match device {
            Out::Device(player) => {
                let headphones = lock(&shared.moment).headphones;
                let (layout, channels) = (player.layout(headphones), player.channels());
                player.play(BLOCK, |samples| {
                    stage.render(shared, &layout, channels, samples)
                })
            }
            Out::File(file) => {
                thread::sleep(file.next.saturating_duration_since(Instant::now()));
                file.next += block;
                let mut samples = [0.0; 2 * BLOCK];
                stage.render(shared, &Layout::Headphones, 2, &mut samples);
                file.write(&samples)
            }
        };
        if !goes_on {
            out = None;
            tried = None;
        }
    }
}

/// Where a voice comes from.
enum Ear {
    Microphone(Recorder),
    File(Vec<f32>, usize, Instant),
}

fn open_ear(id: &str) -> Option<Ear> {
    if let Some(path) = stand_in("IN") {
        let data = std::fs::read(path).ok()?;
        let samples = data.get(44..)?.as_chunks::<2>().0.iter();
        let samples = samples.map(|&x| f32::from(i16::from_le_bytes(x)) / 32_768.0);
        return Some(Ear::File(samples.collect(), 0, Instant::now()));
    }
    if is_silent() {
        return None;
    }
    Recorder::open(id).map(Ear::Microphone)
}

impl Ear {
    // Waits for a moment, and fails if there is nothing more to come.
    fn hear(&mut self, out: &mut Vec<f32>) -> bool {
        match self {
            Self::Microphone(recorder) => recorder.record(out),
            Self::File(samples, at, next) => {
                const STEP: usize = RATE / 100;
                *next += Duration::from_millis(10);
                thread::sleep(next.saturating_duration_since(Instant::now()));
                // Over and over again.
                out.extend(samples.iter().cycle().skip(*at).take(STEP));
                *at = (*at + STEP) % samples.len().max(1);
                !samples.is_empty()
            }
        }
    }
}

fn listen(common: &Common) {
    priority(2);
    let mut ear: Option<(Ear, String, Mouth)> = None;
    let mut tried: Option<Instant> = None;
    let mut samples = Vec::new();
    while !common.over() {
        let (wanted, plain) = {
            let wishes = lock(&common.wishes);
            (
                wishes.microphone.clone().filter(|_| wishes.on),
                wishes.plain,
            )
        };
        let Some(wanted) = wanted else {
            ear = None;
            tried = None;
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        if ear.as_ref().is_some_and(|(_, id, _)| *id != wanted) {
            ear = None;
            tried = None;
        }
        let Some((open, _, mouth)) = &mut ear else {
            if tried.is_none_or(|at| at.elapsed() > RETRY) {
                tried = Some(Instant::now());
                ear = open_ear(&wanted).map(|open| (open, wanted, Mouth::new()));
                common.shared.behind.store(BEHIND, Ordering::Relaxed);
            }
            thread::sleep(Duration::from_millis(20));
            continue;
        };
        samples.clear();
        let goes_on = open.hear(&mut samples);
        let pressed = lock(&common.shared.moment).pressed;
        let mut said = Vec::new();
        mouth.hear(
            &samples,
            pressed,
            plain,
            &mut lock(&common.shared.own),
            &mut said,
        );
        let mut waiting = lock(&common.said);
        waiting.extend(said);
        // Nobody fetches it while a level loads.
        let extra = waiting.len().saturating_sub(50);
        waiting.drain(..extra);
        drop(waiting);
        if !goes_on {
            ear = None;
            tried = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_threads_start_and_end() {
        let crew = Crew::start();
        assert_eq!(crew.threads.len(), 3);
        crew.wish(|wishes| {
            wishes.level = Some(Level {
                name: "no such map".into(),
                folders: Vec::new(),
            });
        });
        assert!(crew.said().is_empty());
        let before = Instant::now();
        drop(crew);
        assert!(before.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_heading_is_as_long_as_it_says() {
        let heading = heading(8);
        assert_eq!(heading.len(), 44);
        assert_eq!(&heading[36..40], b"data");
        assert_eq!(heading[40], 8);
    }
}
