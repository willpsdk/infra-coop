//! How a voice gets to a listener: straight, through walls, around corners, off
//! walls as off mirrors, and as an echo from everywhere at once. All of it is
//! followed through the map as it is at the moment, doors and trains included.

use super::dsp::{BANDS, Bands, CENTRES, RATE, Random, SPEED};
use super::hulls::Vec3;
use super::matter;
use super::rays::{Crowd, ORDER, SPAN, SPANS, STEPS};
use super::trace::{Crossing, NO_PLANE, Scene, along, dot, length, less, unit};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Duration;

// Metres in one of the map's units, which are inches.
pub(crate) const UNIT: f32 = 0.0254;
// Samples for each step of an echo, 4 ms.
pub(crate) const HOP: usize = 192;
const MIRRORS: usize = 20;

/// Somebody who can be heard.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Speaker {
    pub id: u32,
    pub mouth: Vec3,
    pub facing: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Way {
    Straight,
    // As if from a mirror image of the speaker.
    Mirror {
        turn: [Vec3; 3],
        shift: Vec3,
    },
    // By way of the first corner from the listener and the last one.
    Corner {
        first: Vec3,
        last: Vec3,
        between: f32,
    },
}

/// One way for sound to the listener.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Route {
    // The same for as long as it is the same way.
    pub key: u64,
    pub way: Way,
    // What is left of each octave, apart from what the distance does.
    pub gains: Bands,
}

/// What comes back from everywhere, by when it does.
#[derive(Clone, Debug, Default)]
pub(crate) struct Echo {
    pub energy: Vec<Bands>,
    // Where from: as long as 1 if all of it is from one direction.
    pub from: Vec<Vec3>,
}

const ECHO_LEVEL: f32 = 0.5;
const ECHO_LONGEST: f32 = 2.5;

impl Echo {
    pub fn calmer(&self) -> Self {
        let mut calm = self.clone();
        let begins = calm
            .energy
            .iter()
            .position(|step| step.iter().any(|x| *x > 0.0));
        for (i, step) in calm.energy.iter_mut().enumerate() {
            let since = i.saturating_sub(begins.unwrap_or(0)) as f32 * HOP as f32 / RATE as f32;
            let left = ECHO_LEVEL * 10f32.powf(-6.0 * since / ECHO_LONGEST);
            step.iter_mut().for_each(|x| *x *= left);
        }
        calm
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Heard {
    pub id: u32,
    pub routes: Vec<Route>,
    pub echo: Echo,
}

impl Way {
    // Where a sound seems to come from and over how far, for as long as neither
    // has gone far, and how much the speaker faces the way it leaves.
    pub fn follow(&self, speaker: &Speaker, ear: Vec3) -> (Vec3, f32, f32) {
        match *self {
            Self::Straight => {
                let to = less(speaker.mouth, ear);
                let far = length(to).max(0.01);
                let way = to.map(|x| x / far);
                (way, far, -dot(way, speaker.facing))
            }
            Self::Mirror { turn, shift } => {
                let image = turn.map(|row| dot(row, speaker.mouth));
                let to = less(along(image, shift, 1.0), ear);
                let far = length(to).max(0.01);
                let way = to.map(|x| x / far);
                (
                    way,
                    far,
                    -dot(way, turn.map(|row| dot(row, speaker.facing))),
                )
            }
            Self::Corner {
                first,
                last,
                between,
            } => {
                let (to, out) = (less(first, ear), less(last, speaker.mouth));
                let (near, rest) = (length(to).max(0.01), length(out).max(0.01));
                let facing = dot(out, speaker.facing) / rest;
                (to.map(|x| x / near), near + between + rest, facing)
            }
        }
    }
}

// How loud a voice is next to straight in front of the mouth, which is where the
// cosine is 1: as measured by Chu and Warnock for the National Research Council
// of Canada.
pub(crate) fn mouth(cosine: f32) -> Bands {
    const BEHIND: Bands = [2.0, 3.0, 5.0, 7.0, 8.0, 14.0, 18.0, 22.0];
    let off = (0.5 - 0.5 * cosine.clamp(-1.0, 1.0)).powf(1.3);
    BEHIND.map(|loss| 10f32.powf(-loss * off / 20.0))
}

// What a wall that is only so large sends back. Long waves go around it.
fn sends(area: f32, slope: f32, near: f32, far: f32) -> Bands {
    let size = area * UNIT * UNIT * slope.abs().max(0.05);
    let between = 2.0 * near * far / (near + far) * UNIT;
    let edge = SPEED * between / (2.0 * size.max(1e-3));
    CENTRES.map(|frequency| (frequency / edge).min(1.0))
}

// What is left behind an edge that sound has to go so much farther around.
fn bends(farther: f32, twice: bool) -> Bands {
    let most = if twice { 30.0 } else { 25.0 };
    CENTRES.map(|frequency| {
        let waves = farther * UNIT * frequency / SPEED;
        let loss = (10.0 * (3.0 + 40.0 * waves).log10()).min(most);
        10f32.powf(-loss / 20.0)
    })
}

fn mirrored(v: Vec3, plane: &[f32; 4], place: bool) -> Vec3 {
    let normal = [plane[0], plane[1], plane[2]];
    let over = dot(v, normal) - if place { plane[3] } else { 0.0 };
    along(v, normal, -2.0 * over)
}

/// What has been learned about one speaker so far.
struct Known {
    mouth: Vec3,
    // By time: the energy in each octave, and where the middle ones come from.
    steps: Vec<[f32; BANDS + 3]>,
    // What the rays still carried by then.
    carried: Vec<Bands>,
    learned: bool,
    // The shortest way around, with both ends.
    around: Vec<Vec3>,
    // Other ways that might be shorter.
    found: Vec<(f32, Vec<Vec3>)>,
    turns: u64,
    mirrors: Vec<[u32; ORDER]>,
    open: Bands,
}

pub(crate) struct Rooms {
    random: Random,
    crowd: Crowd,
    ear: Vec3,
    known: HashMap<u32, Known>,
    chains: HashMap<[u32; ORDER], u8>,
    lines: Vec<Crossing>,
}

impl Rooms {
    pub fn new(helpers: usize) -> Self {
        Self {
            random: Random::new(251),
            crowd: Crowd::new(helpers),
            ear: [0.0; 3],
            known: HashMap::new(),
            chains: HashMap::new(),
            lines: Vec::new(),
        }
    }

    // Follows sound for as long as it may take, but no more than `most` rays.
    pub fn listen(
        &mut self,
        scene: &Arc<Scene>,
        ear: Vec3,
        speakers: &[Speaker],
        time: Duration,
        most: usize,
    ) -> Vec<Heard> {
        self.known
            .retain(|id, _| speakers.iter().any(|one| one.id == *id));
        let moved = length(less(ear, self.ear));
        self.ear = ear;
        let mut all = Vec::with_capacity(speakers.len());
        let rays = self.crowd.follow(scene, ear, speakers, time, most);
        for (speaker, found) in speakers.iter().zip(&mut rays.found) {
            let mut known = self.known.remove(&speaker.id).unwrap_or_else(|| Known {
                mouth: speaker.mouth,
                steps: vec![[0.0; BANDS + 3]; STEPS],
                carried: vec![[0.0; BANDS]; SPANS],
                learned: false,
                around: Vec::new(),
                found: Vec::new(),
                turns: 0,
                mirrors: Vec::new(),
                open: [0.0; BANDS],
            });
            let gone = moved.max(length(less(speaker.mouth, known.mouth)));
            known.mouth = speaker.mouth;
            // What was true a step away still mostly is.
            let new = if known.learned {
                (0.12 + gone / 60.0).min(1.0)
            } else {
                1.0
            };
            known.learned = true;
            known.learn(&found.steps, &rays.carried, rays.count, new);
            known.found.append(&mut found.ways);
            all.push((speaker, known, new));
        }
        self.chains = std::mem::take(&mut rays.chains);
        let mut heard = Vec::with_capacity(all.len());
        for (speaker, mut known, new) in all {
            let mut routes = Vec::new();
            self.straight(scene, ear, speaker, &mut known, new, &mut routes);
            let rest = self.mirrors(scene, ear, speaker, &mut known, &mut routes);
            let echo = known.echo(&rest);
            self.known.insert(speaker.id, known);
            heard.push(Heard {
                id: speaker.id,
                routes,
                echo,
            });
        }
        heard
    }

    // Straight there, through what is between, or around it.
    fn straight(
        &mut self,
        scene: &Scene,
        ear: Vec3,
        speaker: &Speaker,
        known: &mut Known,
        new: f32,
        routes: &mut Vec<Route>,
    ) {
        let mouth = speaker.mouth;
        let to = less(mouth, ear);
        let far = length(to).max(0.01);
        let clear = scene.clear(ear, mouth);
        // How much of the room a wave needs is open. Nothing casts a sharp
        // shadow in sound: long waves go around a post as if it were not there.
        let side = unit(if to[2].abs() < 0.9 * far {
            [-to[1], to[0], 0.0]
        } else {
            [1.0, 0.0, 0.0]
        });
        let way = to.map(|x| x / far);
        let up = [
            way[1] * side[2] - way[2] * side[1],
            way[2] * side[0] - way[0] * side[2],
            way[0] * side[1] - way[1] * side[0],
        ];
        let start = self.random.part();
        let middle = along(ear, to, 0.4 + 0.2 * self.random.part());
        let open: Bands = std::array::from_fn(|band| {
            let zone = 0.5 * (SPEED / CENTRES[band] * far * UNIT).sqrt();
            let zone = zone.min(if clear { 0.25 } else { 1.5 }) / UNIT;
            let mut seen = 0;
            for i in 0..8 {
                let part = (i as f32 + 0.5) / 8.0;
                let (sin, cos) = (2.0 * PI * (start + i as f32 * 0.618_034)).sin_cos();
                let off = along(side.map(|x| x * cos), up, sin);
                let by = along(middle, off, zone * part.sqrt());
                seen += u32::from(scene.clear(ear, by) && scene.clear(by, mouth));
            }
            let seen = seen as f32 / 8.0;
            if clear { (0.5 + seen).min(1.0) } else { seen }
        });
        let quick = new.max(0.35);
        for (known, open) in known.open.iter_mut().zip(open) {
            *known += (open - *known) * quick;
        }
        let through = self.through(scene, ear, mouth);
        let wet = self.wet(scene, ear, mouth);
        routes.push(Route {
            key: 0,
            way: Way::Straight,
            gains: std::array::from_fn(|i| known.open[i].max(through[i]) * wet[i]),
        });
        let whole = known.open.iter().sum::<f32>() / BANDS as f32;
        if clear && whole > 0.98 {
            known.around.clear();
            return;
        }
        // The way around that was the shortest is a good one to begin with.
        let mut best: Option<(f32, Vec<Vec3>)> = None;
        let mut before = std::mem::take(&mut known.around);
        let old = before.get(1).copied();
        if let [start, .., end] = &mut before[..] {
            (*start, *end) = (ear, mouth);
            known.found.push((0.0, before));
        }
        for (_, mut path) in known.found.drain(..) {
            if !path.windows(2).all(|two| scene.clear(two[0], two[1])) {
                continue;
            }
            tighten(scene, &mut path);
            let long = path
                .windows(2)
                .map(|two| length(less(two[1], two[0])))
                .sum();
            if best.as_ref().is_none_or(|best| long < best.0) {
                best = Some((long, path));
            }
        }
        let Some((long, path)) = best.filter(|(_, path)| path.len() > 2) else {
            return;
        };
        let (first, last) = (path[1], path[path.len() - 2]);
        if old.is_none_or(|old| length(less(old, first)) > 60.0) {
            known.turns += 1;
        }
        let bent = bends(long - far, length(less(first, last)) > 60.0);
        routes.push(Route {
            key: 1 << 32 | known.turns,
            way: Way::Corner {
                first,
                last,
                between: long - length(less(first, ear)) - length(less(last, mouth)),
            },
            gains: std::array::from_fn(|i| {
                bent[i] * (1.0 - known.open[i].powi(2)).max(0.0).sqrt() * wet[i]
            }),
        });
        known.around = path;
    }

    // What comes through everything on the straight line.
    fn through(&mut self, scene: &Scene, ear: Vec3, mouth: Vec3) -> Bands {
        let mut lines = std::mem::take(&mut self.lines);
        scene.crossings(ear, mouth, &mut lines);
        lines.sort_by(|a, b| a.enters.total_cmp(&b.enters));
        let mut gains = [1.0; BANDS];
        let mut wall: Option<Crossing> = None;
        let mut pass = |wall: Crossing| {
            let left = matter::of(wall.matter).passes((wall.leaves - wall.enters) * UNIT);
            for (gain, left) in gains.iter_mut().zip(left) {
                *gain *= left;
            }
        };
        for &line in &lines {
            match &mut wall {
                // Pieces that lie in each other are one wall.
                Some(wall) if line.enters <= wall.leaves + 0.1 && line.matter == wall.matter => {
                    wall.leaves = wall.leaves.max(line.leaves);
                }
                _ => {
                    if let Some(whole) = wall.replace(line) {
                        pass(whole);
                    }
                }
            }
        }
        if let Some(whole) = wall {
            pass(whole);
        }
        self.lines = lines;
        gains
    }

    // Hardly any sound gets through the top of water, and not much along it.
    fn wet(&self, scene: &Scene, ear: Vec3, mouth: Vec3) -> Bands {
        match (scene.map.under_water(ear), scene.map.under_water(mouth)) {
            (false, false) => [1.0; BANDS],
            (true, true) => [0.7, 0.6, 0.45, 0.3, 0.17, 0.08, 0.03, 0.01],
            _ => [0.12, 0.1, 0.07, 0.04, 0.02, 0.008, 0.003, 0.001],
        }
    }

    // The mirror images that can be seen. Returns the steps of an echo that the
    // weaker ones belong in, which are too many to be heard apart.
    fn mirrors(
        &mut self,
        scene: &Scene,
        ear: Vec3,
        speaker: &Speaker,
        known: &mut Known,
        routes: &mut Vec<Route>,
    ) -> Vec<(usize, Bands, Vec3)> {
        for chain in &known.mirrors {
            self.chains.entry(*chain).or_insert(0);
        }
        let mut found: Vec<(f32, [u32; ORDER], Route)> = Vec::new();
        for chain in self.chains.keys() {
            if let Some((loud, route)) = mirror(scene, ear, speaker, chain) {
                found.push((loud, *chain, route));
            }
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        known.mirrors.clear();
        let mut rest = Vec::new();
        for (i, (_, chain, route)) in found.into_iter().enumerate() {
            if i < MIRRORS {
                known.mirrors.push(chain);
                routes.push(route);
                continue;
            }
            let (way, far, facing) = route.way.follow(speaker, ear);
            let metres = (far * UNIT).max(0.5);
            let step = (metres / SPEED * RATE as f32) as usize / HOP;
            let loud = mouth(facing);
            let energy = std::array::from_fn(|i| (route.gains[i] * loud[i] / metres).powi(2));
            rest.push((step, energy, way));
        }
        rest
    }
}

// Whether a voice reaches the ear off these walls, first the one that is nearest
// to the ear, and how loud that is.
fn mirror(
    scene: &Scene,
    ear: Vec3,
    speaker: &Speaker,
    chain: &[u32; ORDER],
) -> Option<(f32, Route)> {
    let walls = &scene.map.still.walls;
    let count = chain
        .iter()
        .position(|&wall| wall == NO_PLANE)
        .unwrap_or(ORDER);
    let mut images = [speaker.mouth; ORDER + 1];
    for i in (0..count).rev() {
        let plane = &walls.get(chain[i] as usize)?.plane;
        let normal = [plane[0], plane[1], plane[2]];
        // Only what is in front of a wall is in the mirror.
        if dot(images[i + 1], normal) - plane[3] < 0.05 {
            return None;
        }
        images[i] = mirrored(images[i + 1], plane, true);
    }
    let whole = length(less(images[0], ear));
    let mut gains = [1.0; BANDS];
    let (mut from, mut gone) = (ear, 0.0);
    for i in 0..count {
        let wall = &walls[chain[i] as usize];
        let normal = [wall.plane[0], wall.plane[1], wall.plane[2]];
        let way = unit(less(images[i], from));
        let slope = dot(way, normal);
        if slope > -1e-3 {
            return None;
        }
        let far = (wall.plane[3] - dot(from, normal)) / slope;
        if far <= 0.0 {
            return None;
        }
        let hit = scene.first(from, way, far + 1.0)?;
        if hit.wall != chain[i] {
            return None;
        }
        gone += far;
        let matter = matter::of(hit.matter);
        let small = sends(wall.area, slope, gone.max(1.0), (whole - gone).max(1.0));
        for band in 0..BANDS {
            let left = (1.0 - matter.absorbs[band]) * (1.0 - matter.scatters);
            gains[band] *= left.max(0.0).sqrt() * small[band];
        }
        from = along(along(from, way, far), normal, 0.1);
    }
    if !scene.clear(from, speaker.mouth) {
        return None;
    }
    // The whole chain of mirrors as one turn and a shift.
    let mut key = 0xCBF2_9CE4_8422_2325u64;
    let mut axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut shift = [0.0; 3];
    for i in (0..count).rev() {
        let plane = &walls[chain[i] as usize].plane;
        axes = axes.map(|axis| mirrored(axis, plane, false));
        shift = mirrored(shift, plane, true);
        key = (key ^ u64::from(chain[i]) ^ 0x100).wrapping_mul(0x0100_0000_01B3);
    }
    let turn = std::array::from_fn(|row| std::array::from_fn(|column| axes[column][row]));
    let route = Route {
        key: key | 1 << 63,
        way: Way::Mirror { turn, shift },
        gains,
    };
    let loud = gains[3..6].iter().sum::<f32>() / (whole * UNIT).max(0.5);
    Some((loud, route))
}

// Pulls a way around corners as short as it gets, like a string.
fn tighten(scene: &Scene, path: &mut Vec<Vec3>) {
    for round in 0..7 {
        let mut i = 0;
        while i + 2 < path.len() {
            let last = (i + 2..path.len())
                .rev()
                .find(|&k| scene.clear(path[i], path[k]));
            if let Some(last) = last {
                path.drain(i + 1..last);
            }
            i += 1;
        }
        if round == 6 || path.len() < 3 || path.len() > 16 {
            break;
        }
        // Cuts every corner as far as there is room to.
        let mut cut = vec![path[0]];
        for i in 1..path.len() - 1 {
            let (before, now, after) = (*cut.last().unwrap_or(&path[0]), path[i], path[i + 1]);
            let (back, on) = (less(before, now), less(after, now));
            let ends = |part: f32| [along(now, back, part), along(now, on, part)];
            let (mut low, mut high) = (0.0, 0.95);
            for _ in 0..7 {
                let half = 0.5 * (low + high);
                let [a, b] = ends(half);
                if scene.clear(a, b) {
                    low = half;
                } else {
                    high = half;
                }
            }
            if low > 0.0 {
                cut.extend(ends(low));
            } else {
                cut.push(now);
            }
        }
        cut.push(path[path.len() - 1]);
        *path = cut;
    }
}

impl Known {
    // Adds what the last rays found to what was known before.
    fn learn(&mut self, steps: &[[f32; BANDS + 3]], carried: &[Bands], rays: usize, new: f32) {
        // Each of the rays stands for its part of all directions.
        let scale = 4.0 / rays.max(1) as f32;
        for (sum, fresh) in self.steps.iter_mut().zip(steps) {
            for (x, y) in sum.iter_mut().zip(fresh) {
                *x += (y * scale - *x) * new;
            }
        }
        for (sum, fresh) in self.carried.iter_mut().zip(carried) {
            for (x, y) in sum.iter_mut().zip(fresh) {
                *x += (y * scale - *x) * new;
            }
        }
    }

    // Makes an echo of that. How it dies away is in how much the rays carry. How
    // many of them meet the speaker says no more than how strong it is, since
    // late in an echo that is a matter of luck.
    fn echo(&self, rest: &[(usize, Bands, Vec3)]) -> Echo {
        let mut steps = self.steps.clone();
        for (step, energy, way) in rest {
            if let Some(sum) = steps.get_mut(*step) {
                let middle = (energy[3] + energy[4] + energy[5]) / 3.0;
                for (x, y) in sum.iter_mut().zip(energy) {
                    *x += y;
                }
                for (x, y) in sum[BANDS..].iter_mut().zip(way) {
                    *x += y * middle;
                }
            }
        }
        let begins = steps
            .iter()
            .position(|step| step[..BANDS].iter().any(|x| *x > 0.0));
        let Some(begins) = begins else {
            return Echo::default();
        };
        let carried = self.carried_by_step();
        // Sums from the start, of what was found and of what was carried.
        let mut sums = vec![[0.0f64; 2 * BANDS + 3]; STEPS + 1];
        for i in 0..STEPS {
            for k in 0..2 * BANDS + 3 {
                let more = if k < BANDS + 3 {
                    steps[i][k]
                } else {
                    carried[i][k - BANDS - 3]
                };
                sums[i + 1][k] = sums[i][k] + f64::from(more);
            }
        }
        let mut energy = vec![[0.0; BANDS]; STEPS];
        let mut from = vec![[0.0; 3]; STEPS];
        for i in begins..STEPS {
            // Late echoes run into each other, and fewer rays tell of them.
            let since = (i - begins) as f32;
            let wide = (since * (0.1 + 0.25 * since / (since + 100.0))) as usize;
            let low = i.saturating_sub(wide).max(begins);
            let high = (i + wide + 1).min(STEPS);
            let sum = |k: usize| sums[high][k] - sums[low][k];
            let mut found = 0.0;
            for band in 0..BANDS {
                let carries = sum(BANDS + 3 + band);
                if carries > 0.0 {
                    energy[i][band] = (sum(band) / carries) as f32 * carried[i][band];
                }
                if (3..6).contains(&band) {
                    found += sum(band) / 3.0;
                }
            }
            from[i] = std::array::from_fn(|axis| (sum(BANDS + axis) / found.max(1e-20)) as f32);
        }
        // Ends where nobody would hear it.
        let loudest = energy.iter().flatten().fold(0.0f32, |most, &x| most.max(x));
        let end = energy
            .iter()
            .rposition(|step| step.iter().any(|&x| x > loudest * 1e-6));
        let end = end.map_or(0, |end| end + 1);
        if end == STEPS {
            // There is more than is worked out, so it does not break off.
            let last = STEPS / 4;
            for (i, step) in energy[STEPS - last..].iter_mut().enumerate() {
                let left = 1.0 - (i + 1) as f32 / last as f32;
                step.iter_mut().for_each(|x| *x *= left * left);
            }
        }
        energy.truncate(end);
        from.truncate(end);
        Echo { energy, from }
    }

    // How much the rays still carry at each step.
    fn carried_by_step(&self) -> Vec<Bands> {
        let mut out = Vec::with_capacity(STEPS);
        for two in self.carried.windows(2) {
            for i in 0..SPAN {
                let part = i as f32 / SPAN as f32;
                out.push(std::array::from_fn(|band| {
                    let (now, next) = (two[0][band], two[1][band]);
                    if now > 0.0 && next > 0.0 {
                        now * (next / now).powf(part)
                    } else {
                        now * (1.0 - part)
                    }
                }));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::hulls::Piece;
    use crate::talk::map::Map;
    use crate::talk::trace::tests::{add, block};
    use crate::talk::trace::{Builder, Tree};

    const LONG: Duration = Duration::from_secs(60);

    fn world(pieces: &[Piece]) -> Arc<Scene> {
        let mut world = Builder::default();
        for piece in pieces {
            add(&mut world, piece);
        }
        scene(world.build())
    }

    fn scene(still: Tree) -> Arc<Scene> {
        Arc::new(Scene {
            map: Arc::new(Map {
                still,
                ..Map::default()
            }),
            movers: Vec::new(),
        })
    }

    // A room of these inside measures, with walls of one matter.
    fn room(size: Vec3, matter: u8) -> Vec<Piece> {
        let mut walls = Vec::new();
        for axis in 0..3 {
            for far in [false, true] {
                let mut low = [-20.0; 3];
                let mut high = size.map(|x| x + 20.0);
                if far {
                    low[axis] = size[axis];
                } else {
                    high[axis] = 0.0;
                }
                walls.push(block(low, high, matter));
            }
        }
        walls
    }

    // How long it takes to die away by 60 decibels, going by what lies between
    // these two levels. Added up from the end, as Schroeder does.
    fn dies_away(energy: &[Bands], band: usize, from: f32, to: f32) -> f32 {
        let mut sums: Vec<f32> = energy.iter().map(|step| step[band]).collect();
        for i in (1..sums.len()).rev() {
            sums[i - 1] += sums[i];
        }
        let when = |db: f32| {
            let level = sums[0] * 10f32.powf(-db / 10.0);
            sums.iter().position(|&x| x < level).unwrap() as f32
        };
        (when(to) - when(from)) * 60.0 / (to - from) * HOP as f32 / RATE as f32
    }

    #[test]
    fn a_room_echoes_as_long_and_loud_as_the_books_say() {
        // Five by six by three metres of plaster.
        let metres = [5.0, 6.0, 3.0];
        let scene = world(&room(metres.map(|x| x / UNIT), 6));
        let speaker = Speaker {
            id: 3,
            mouth: [1.2, 1.5, 1.6].map(|x| x / UNIT),
            facing: [0.0, 0.0, 1.0],
        };
        let ear = [3.9, 4.3, 1.4].map(|x| x / UNIT);
        let heard = Rooms::new(0).listen(&scene, ear, &[speaker], LONG, 6000);
        let heard = &heard[0];
        let absorbs = matter::of(6).absorbs;
        let surface = 2.0 * (5.0 * 6.0 + 5.0 * 3.0 + 6.0 * 3.0);
        let volume: f32 = metres.iter().product();
        for band in [2, 3, 4, 5] {
            // Eyring's time for 60 decibels.
            let eyring = 0.161 * volume / (-surface * (1.0 - absorbs[band]).ln());
            let time = dies_away(&heard.echo.energy, band, 5.0, 25.0);
            assert!(
                (0.8..1.35).contains(&(time / eyring)),
                "{band}: {time} {eyring}"
            );
            // How strong it is next to the same voice a metre away.
            let loud: f32 = (0..200)
                .map(|i| mouth(i as f32 / 100.0 - 0.995)[band].powi(2) / 200.0)
                .sum();
            let absorbed = surface * absorbs[band];
            let wanted = loud * 16.0 * PI * (1.0 - absorbs[band]) / absorbed;
            let mirrors: f32 = heard
                .routes
                .iter()
                .skip(1)
                .map(|route| {
                    let (_, far, facing) = route.way.follow(&speaker, ear);
                    (route.gains[band] * mouth(facing)[band] / (far * UNIT)).powi(2)
                })
                .sum();
            let echo: f32 = heard.echo.energy.iter().map(|step| step[band]).sum();
            let got = echo + mirrors;
            assert!(
                (0.75..1.33).contains(&(got / wanted)),
                "{band}: {got} {wanted}"
            );
        }
    }

    #[test]
    fn long_echoes_are_calmed_the_most() {
        let ring = |seconds: f32| Echo {
            energy: (0..2000)
                .map(|i| {
                    let at = i as f32 * HOP as f32 / RATE as f32;
                    [10f32.powf(-6.0 * at / seconds); BANDS]
                })
                .collect(),
            from: vec![[0.0; 3]; 2000],
        };
        let whole = |echo: &Echo| echo.energy.iter().map(|step| step[4]).sum::<f32>();
        let less = |seconds: f32| {
            let echo = ring(seconds);
            10.0 * (whole(&echo) / whole(&echo.calmer())).log10()
        };
        let (short, long) = (less(0.4), less(5.0));
        assert!((3.0..4.5).contains(&short), "{short}");
        assert!((7.0..9.0).contains(&long), "{long}");
        assert!(Echo::default().calmer().energy.is_empty());
    }

    #[test]
    fn a_long_echo_is_followed_to_its_end() {
        // A little room of bare concrete, where sound meets 200 walls a second.
        let metres = [3.0, 2.5, 2.2];
        let scene = world(&room(metres.map(|x| x / UNIT), 0));
        let speaker = Speaker {
            id: 3,
            mouth: [0.8, 0.9, 1.6].map(|x| x / UNIT),
            facing: [1.0, 0.0, 0.0],
        };
        let ear = [2.3, 1.7, 1.5].map(|x| x / UNIT);
        let heard = Rooms::new(0).listen(&scene, ear, &[speaker], LONG, 6000);
        let surface = 2.0 * (3.0 * 2.5 + 3.0 * 2.2 + 2.5 * 2.2);
        let volume: f32 = metres.iter().product();
        for band in [2, 3, 4] {
            let absorbs = matter::of(0).absorbs[band];
            let eyring = 0.161 * volume / (-surface * (1.0 - absorbs).ln());
            let early = dies_away(&heard[0].echo.energy, band, 5.0, 20.0);
            let late = dies_away(&heard[0].echo.energy, band, 20.0, 45.0);
            for time in [early, late] {
                assert!(
                    (0.8..1.3).contains(&(time / eyring)),
                    "{band}: {early} {late} {eyring}"
                );
            }
        }
    }

    #[test]
    fn helpers_find_the_same() {
        let scene = world(&room([400.0, 260.0, 130.0], 0));
        let speakers = [[60.0, 60.0, 60.0], [330.0, 200.0, 70.0]].map(|mouth| Speaker {
            id: mouth[0] as u32,
            mouth,
            facing: [1.0, 0.0, 0.0],
        });
        let ear = [150.0, 200.0, 50.0];
        let [alone, together] =
            [0, 3].map(|helpers| Rooms::new(helpers).listen(&scene, ear, &speakers, LONG, 6000));
        for (one, other) in alone.iter().zip(&together) {
            assert_eq!(one.id, other.id);
            assert_eq!(one.routes.len(), other.routes.len());
            for band in 1..7 {
                for steps in [0..50, 50..200, 200..500] {
                    let [a, b] = [one, other].map(|heard| -> f32 {
                        let part = heard.echo.energy.get(steps.clone()).unwrap_or_default();
                        part.iter().map(|step| step[band]).sum()
                    });
                    assert!((0.8..1.25).contains(&(a / b)), "{band} {steps:?}: {a} {b}");
                }
            }
        }
    }

    #[test]
    fn walls_are_mirrors() {
        let scene = world(&room([200.0, 300.0, 120.0], 7));
        let speaker = Speaker {
            id: 1,
            mouth: [50.0, 60.0, 60.0],
            facing: [1.0, 0.0, 0.0],
        };
        let ear = [150.0, 200.0, 50.0];
        let heard = Rooms::new(0).listen(&scene, ear, &[speaker], LONG, 2000);
        let far = |route: &Route| route.way.follow(&speaker, ear).1;
        let straight = length(less(speaker.mouth, ear));
        assert!((far(&heard[0].routes[0]) - straight).abs() < 0.01);
        assert!(heard[0].routes[0].gains.iter().all(|gain| *gain > 0.99));
        for axis in 0..3 {
            for wall in [0.0, [200.0, 300.0, 120.0][axis]] {
                let mut image = speaker.mouth;
                image[axis] = 2.0 * wall - image[axis];
                let wanted = length(less(image, ear));
                let found = heard[0]
                    .routes
                    .iter()
                    .any(|route| (far(route) - wanted).abs() < 0.1);
                assert!(found, "{axis} {wall}");
            }
        }
        // What is heard next has the same names for the same ways.
        let mut rooms = Rooms::new(0);
        let keys = |heard: Vec<Heard>| {
            let mut keys: Vec<u64> = heard[0].routes.iter().map(|route| route.key).collect();
            keys.sort_unstable();
            keys
        };
        let one = keys(rooms.listen(&scene, ear, &[speaker], LONG, 2000));
        assert_eq!(one, keys(rooms.listen(&scene, ear, &[speaker], LONG, 2000)));
    }

    #[test]
    fn a_voice_comes_around_a_corner() {
        // A wall with an end, in the open.
        let mut pieces = room([2000.0, 2000.0, 400.0], 1);
        pieces.push(block([1000.0, -10.0, 0.0], [1010.0, 1200.0, 400.0], 0));
        pieces.push(block([-10.0, -10.0, -5.0], [2010.0, 2010.0, 1.0], 0));
        let scene = world(&pieces);
        let speaker = Speaker {
            id: 1,
            mouth: [1200.0, 900.0, 64.0],
            facing: [-1.0, 0.0, 0.0],
        };
        let ear = [800.0, 900.0, 64.0];
        let mut rooms = Rooms::new(0);
        let mut heard = Vec::new();
        for _ in 0..4 {
            heard = rooms.listen(&scene, ear, &[speaker], LONG, 1000);
        }
        let straight = &heard[0].routes[0];
        assert!(straight.gains[4] < 0.003, "{:?}", straight.gains);
        let around = heard[0]
            .routes
            .iter()
            .find(|route| matches!(route.way, Way::Corner { .. }))
            .unwrap();
        let (way, far, _) = around.way.follow(&speaker, ear);
        // By way of the end of the wall, which is at 1200.
        let wanted = 2.0 * (195.0f32.powi(2) + 300.0f32.powi(2)).sqrt() + 10.0;
        assert!((far - wanted).abs() < 12.0, "{far} {wanted}");
        assert!(way[1] > 0.75, "{way:?}");
        // Low sounds come around better than high ones.
        assert!(around.gains[1] > 1.5 * around.gains[5]);
        assert!((0.05..0.1).contains(&around.gains[4]), "{:?}", around.gains);
        // A thin post in the way is hardly there for sound.
        let mut pieces = room([2000.0, 2000.0, 400.0], 1);
        pieces.push(block([998.0, 895.0, 0.0], [1002.0, 905.0, 400.0], 0));
        let heard = Rooms::new(0).listen(&world(&pieces), ear, &[speaker], LONG, 1000);
        assert!(
            heard[0].routes[0].gains[3] > 0.7,
            "{:?}",
            heard[0].routes[0].gains
        );
    }
}
