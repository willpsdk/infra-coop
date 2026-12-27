//! Follows sound backwards from an ear through the map, on several processors at
//! once. A ray knows how much of the sound it still carries, and wherever it
//! lands, whoever can be seen from there is heard from there too.

use super::crew;
use super::dsp::{BANDS, Bands, RATE, Random, SPEED};
use super::hulls::Vec3;
use super::matter::{self, SKY};
use super::rooms::{HOP, Speaker, UNIT, mouth};
use super::trace::{NO_PLANE, Scene, along, dot, length, less, unit};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(super) const STEPS: usize = 1024;
// How often it is looked how much the rays still carry, in steps.
pub(super) const SPAN: usize = 8;
pub(super) const SPANS: usize = STEPS / SPAN + 1;
// Off how many walls a mirror image is followed.
pub(super) const ORDER: usize = 3;
// After so many walls, one ray in four goes on for all four.
const FEWER: [usize; 2] = [32, 128];
const BOUNCES: usize = 640;
// Up to here a ray looks for everybody, later on for one after the other.
const CORNERS: usize = 6;
// So many rays are enough to find the mirrors.
const SCOUTS: usize = 384;
const FAR: f32 = 30_000.0;
const BATCH: usize = 8;
const STACK: usize = 512 * 1024;

/// What the rays found out about one speaker: by time the energy in each octave
/// and where the middle ones come from, and the shortest ways there.
#[derive(Default)]
pub(super) struct Found {
    pub steps: Vec<[f32; BANDS + 3]>,
    pub ways: Vec<(f32, Vec<Vec3>)>,
}

impl Found {
    fn way(&mut self, whole: f32, path: impl FnOnce() -> Vec<Vec3>) {
        let worst = self.ways.last().map_or(f32::INFINITY, |way| way.0);
        if whole < worst || self.ways.len() < 3 {
            let place = self.ways.partition_point(|way| way.0 < whole);
            self.ways.insert(place, (whole, path()));
            self.ways.truncate(3);
        }
    }
}

/// Rays and what they found.
pub(super) struct Rays {
    random: Random,
    pub count: usize,
    pub carried: Vec<Bands>,
    pub found: Vec<Found>,
    // Walls that were hit one after the other, and what the last is made of.
    pub chains: HashMap<[u32; ORDER], u8>,
}

fn step(far: f32) -> usize {
    (far * UNIT / SPEED * RATE as f32) as usize / HOP
}

// One of the directions that are spread evenly over a ball.
fn direction(index: u32) -> Vec3 {
    let i = f64::from(index);
    let up = 2.0 * (i * 0.754_877_666_246_692_7).fract() as f32 - 1.0;
    let around = 2.0 * PI * (i * 0.569_840_290_998_053_2).fract() as f32;
    let wide = (1.0 - up * up).max(0.0).sqrt();
    [wide * around.cos(), wide * around.sin(), up]
}

impl Rays {
    fn new(seed: u64) -> Self {
        Self {
            random: Random::new(seed),
            count: 0,
            carried: Vec::new(),
            found: Vec::new(),
            chains: HashMap::new(),
        }
    }

    fn begin(&mut self, speakers: usize) {
        self.count = 0;
        self.chains.clear();
        self.carried.clear();
        self.carried.resize(SPANS, [0.0; BANDS]);
        self.found.resize_with(speakers, Found::default);
        for found in &mut self.found {
            found.steps.clear();
            found.steps.resize(STEPS, [0.0; BANDS + 3]);
            found.ways.clear();
        }
    }

    fn work(&mut self, round: &Round) {
        self.begin(round.speakers.len());
        loop {
            let from = round.next.fetch_add(BATCH, Ordering::Relaxed);
            if from >= round.most || from > 0 && Instant::now() >= round.until {
                break;
            }
            for i in from..from + BATCH {
                self.follow(round, i);
            }
            self.count += BATCH;
        }
    }

    fn add(&mut self, other: &mut Self) {
        self.count += other.count;
        for (sum, more) in self.carried.iter_mut().zip(&other.carried) {
            sum.iter_mut().zip(more).for_each(|(x, y)| *x += y);
        }
        for (found, more) in self.found.iter_mut().zip(&mut other.found) {
            for (sum, more) in found.steps.iter_mut().zip(&more.steps) {
                sum.iter_mut().zip(more).for_each(|(x, y)| *x += y);
            }
            for (whole, path) in more.ways.drain(..) {
                found.way(whole, || path);
            }
        }
        self.chains.extend(other.chains.drain());
    }

    // Follows one ray until nothing is left of it.
    fn follow(&mut self, round: &Round, number: usize) {
        let Round {
            scene,
            ear,
            speakers,
            ..
        } = round;
        let index = round.base.wrapping_add(number as u32);
        let first = direction(index);
        let (mut from, mut way) = (*ear, first);
        let mut left = [1.0; BANDS];
        let mut far = 0.0;
        let mut chain = [NO_PLANE; ORDER];
        let mut mirrored = true;
        let mut points = [[0.0; 3]; CORNERS];
        for bounce in 0..BOUNCES {
            if let Some(stage) = FEWER.iter().position(|&after| after == bounce) {
                if !index.is_multiple_of(4 << (2 * stage)) {
                    return;
                }
                left.iter_mut().for_each(|left| *left *= 4.0);
            }
            let Some(hit) = scene.first(from, way, FAR) else {
                return;
            };
            // Sound on its way into the open is lost already.
            if hit.matter == SKY {
                return;
            }
            let next = |far: f32| step(far) / SPAN + 1;
            let since = if bounce == 0 { 0 } else { next(far) };
            far += hit.distance;
            for carried in self.carried.iter_mut().take(next(far)).skip(since) {
                carried.iter_mut().zip(&left).for_each(|(x, y)| *x += y);
            }
            if step(far) >= STEPS {
                return;
            }
            let matter = matter::of(hit.matter);
            for (left, absorbs) in left.iter_mut().zip(&matter.absorbs) {
                *left *= 1.0 - absorbs;
            }
            if left.iter().all(|&left| left < 1e-6) {
                return;
            }
            let at = along(along(from, way, hit.distance), hit.normal, 0.1);
            if let Some(point) = points.get_mut(bounce) {
                *point = at;
            }
            mirrored &= bounce < ORDER && hit.wall != NO_PLANE;
            let share = if mirrored {
                chain[bounce] = hit.wall;
                if number < SCOUTS {
                    self.chains.entry(chain).or_insert(hit.matter);
                }
                // The rest is left to the mirror images.
                matter.scatters
            } else {
                1.0
            };
            let several = if bounce < CORNERS { 1 } else { speakers.len() };
            let turn = bounce + index as usize;
            for i in (turn % several.max(1)..speakers.len()).step_by(several.max(1)) {
                let speaker = &speakers[i];
                let to = less(speaker.mouth, at);
                let near = length(to);
                let slope = dot(to, hit.normal) / near.max(0.01);
                let whole = far + near;
                if slope <= 0.0 || step(whole) >= STEPS || !scene.clear(at, speaker.mouth) {
                    continue;
                }
                let loud = mouth(-dot(to, speaker.facing) / near.max(0.01));
                let metres = (near * UNIT).max(0.5);
                let share = share * slope * several as f32 / (metres * metres);
                let found = &mut self.found[i];
                let sum = &mut found.steps[step(whole)];
                let mut middle = 0.0;
                for band in 0..BANDS {
                    let energy = left[band] * share * loud[band] * loud[band];
                    sum[band] += energy;
                    if (3..6).contains(&band) {
                        middle += energy / 3.0;
                    }
                }
                for axis in 0..3 {
                    sum[BANDS + axis] += middle * first[axis];
                }
                if bounce < CORNERS {
                    found.way(whole, || {
                        let mut path = vec![*ear];
                        path.extend_from_slice(&points[..=bounce]);
                        path.push(speaker.mouth);
                        path
                    });
                }
            }
            if self.random.part() < matter.scatters {
                mirrored = false;
                let [x, y] = self.random.normal();
                let [z, _] = self.random.normal();
                // Lambert's law: a ball that rests on the wall.
                way = unit(along(unit([x, y, z]), hit.normal, 1.001));
            } else {
                way = along(way, hit.normal, -2.0 * dot(way, hit.normal));
            }
            from = at;
        }
    }
}

/// What is to be followed at the moment.
struct Round {
    scene: Arc<Scene>,
    ear: Vec3,
    speakers: Vec<Speaker>,
    // The number of the first ray, and how many have been begun.
    base: u32,
    next: AtomicUsize,
    most: usize,
    until: Instant,
}

struct Helper {
    work: Option<Sender<(Arc<Round>, Rays)>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.work = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Follows rays together with some helpers.
pub(super) struct Crowd {
    own: Rays,
    // Those of the helpers, while they have nothing to do.
    others: Vec<Rays>,
    helpers: Vec<Helper>,
    done: Receiver<Rays>,
    base: u32,
}

impl Crowd {
    pub fn new(helpers: usize) -> Self {
        let (back, done) = channel::<Rays>();
        let helpers = (0..helpers).filter_map(|_| {
            let back = back.clone();
            let (work, tasks) = channel::<(Arc<Round>, Rays)>();
            let run = move || {
                crew::in_the_background();
                for (round, mut rays) in tasks {
                    rays.work(&round);
                    // Whoever is told that it is done may want the scene back.
                    drop(round);
                    if back.send(rays).is_err() {
                        break;
                    }
                }
            };
            let thread = thread::Builder::new()
                .name("infra_mp echo".into())
                .stack_size(STACK)
                .spawn(run);
            // Without them it only takes longer.
            Some(Helper {
                work: Some(work),
                thread: Some(thread.ok()?),
            })
        });
        let helpers: Vec<Helper> = helpers.collect();
        Self {
            own: Rays::new(1994),
            others: (0..helpers.len())
                .map(|i| Rays::new(1995 + i as u64))
                .collect(),
            helpers,
            done,
            base: 0,
        }
    }

    // Follows sound for as long as it may take, but no more than `most` rays.
    pub fn follow(
        &mut self,
        scene: &Arc<Scene>,
        ear: Vec3,
        speakers: &[Speaker],
        time: Duration,
        most: usize,
    ) -> &mut Rays {
        let round = Arc::new(Round {
            scene: scene.clone(),
            ear,
            speakers: speakers.to_vec(),
            base: self.base,
            next: AtomicUsize::new(0),
            most,
            until: Instant::now() + time,
        });
        let mut away = 0;
        for helper in &self.helpers {
            if let (Some(work), Some(rays)) = (&helper.work, self.others.pop()) {
                match work.send((round.clone(), rays)) {
                    Ok(()) => away += 1,
                    Err(back) => self.others.push(back.0.1),
                }
            }
        }
        self.own.work(&round);
        for _ in 0..away {
            let Ok(mut rays) = self.done.recv() else {
                break;
            };
            self.own.add(&mut rays);
            self.others.push(rays);
        }
        let begun = round.next.load(Ordering::Relaxed);
        self.base = self.base.wrapping_add(begun as u32);
        &mut self.own
    }
}
