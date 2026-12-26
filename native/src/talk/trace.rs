//! Finds what lies along a straight line, fast enough for a few million lines
//! each second. The shapes are sorted into a tree of boxes with four branches
//! at each fork, which the processor looks at together.

use super::hulls::{Piece, Vec3};
use super::map::Stand;
use std::arch::x86::{
    __m128, _mm_add_ps, _mm_and_ps, _mm_andnot_ps, _mm_cmpgt_ps, _mm_cmple_ps, _mm_cmplt_ps,
    _mm_div_ps, _mm_load_ps, _mm_max_ps, _mm_min_ps, _mm_movemask_ps, _mm_mul_ps, _mm_or_ps,
    _mm_set1_ps, _mm_storeu_ps, _mm_sub_ps,
};
use std::collections::HashMap;
use std::sync::Arc;

// A face that is not one of the map's flat walls.
pub(crate) const NO_PLANE: u32 = u32::MAX;
const LEAF: u32 = 1 << 31;
const TRIANGLE: u32 = 1 << 31;
const COUNT_AT: u32 = 27;
const FIRST: u32 = (1 << COUNT_AT) - 1;
const IN_LEAF: usize = 1;
const BINS: usize = 12;

pub(crate) fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn less(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

// So far from a point in a direction.
pub(crate) fn along(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [a[0] + b[0] * t, a[1] + b[1] * t, a[2] + b[2] * t]
}

pub(crate) fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

pub(crate) fn unit(a: Vec3) -> Vec3 {
    let length = length(a).max(1e-9);
    a.map(|x| x / length)
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    pub low: Vec3,
    pub high: Vec3,
}

impl Bounds {
    pub const NONE: Self = Self {
        low: [f32::INFINITY; 3],
        high: [f32::NEG_INFINITY; 3],
    };

    pub fn around(points: &[Vec3]) -> Self {
        points
            .iter()
            .fold(Self::NONE, |bounds, &point| bounds.with(point))
    }

    fn with(self, point: Vec3) -> Self {
        Self {
            low: std::array::from_fn(|i| self.low[i].min(point[i])),
            high: std::array::from_fn(|i| self.high[i].max(point[i])),
        }
    }

    fn and(self, other: &Self) -> Self {
        self.with(other.low).with(other.high)
    }

    fn surface(&self) -> f32 {
        let [x, y, z] = less(self.high, self.low).map(|side| side.max(0.0));
        x * y + y * z + z * x
    }

    fn middle(&self, axis: usize) -> f32 {
        0.5 * (self.low[axis] + self.high[axis])
    }
}

/// Where a line meets something.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    pub distance: f32,
    // Points back to where the line came from.
    pub normal: Vec3,
    pub matter: u8,
    pub wall: u32,
}

/// The way of a line through something: in, out, and what of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Crossing {
    pub enters: f32,
    pub leaves: f32,
    pub matter: u8,
}

/// A flat face of the map, made of all the pieces that lie in it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wall {
    pub plane: [f32; 4],
    pub area: f32,
}

// Four planes of a shape, by axis, and how far along each lies.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Four([[f32; 4]; 4]);

#[derive(Clone, Copy)]
struct Shape {
    // Where its planes start, in fours, and how many there are.
    first: u32,
    count: u32,
    // Where the numbers of its walls start, if it has any.
    walls: u32,
}

#[derive(Clone, Copy)]
struct Triangle {
    corner: Vec3,
    sides: [Vec3; 2],
    matter: u8,
}

#[repr(C, align(16))]
#[derive(Clone)]
struct Node {
    // The low and the high ends along each axis, for four boxes.
    ends: [[[f32; 4]; 3]; 2],
    next: [u32; 4],
}

#[derive(Default)]
pub(crate) struct Tree {
    nodes: Vec<Node>,
    items: Vec<u32>,
    shapes: Vec<Shape>,
    planes: Vec<Four>,
    matters: Vec<u8>,
    numbers: Vec<u32>,
    triangles: Vec<Triangle>,
    pub walls: Vec<Wall>,
}

#[derive(Default)]
pub(crate) struct Builder {
    tree: Tree,
    bounds: Vec<Bounds>,
    known: HashMap<[i32; 4], u32>,
}

impl Builder {
    // One of the map's own walls, with the size of each side.
    pub fn wall(&mut self, sides: impl Iterator<Item = ([f32; 4], u8, f32)>, corners: &[Vec3]) {
        let first = self.tree.numbers.len() as u32;
        let sides: Vec<_> = sides.collect();
        for &(plane, _, area) in &sides {
            let key = [
                (plane[0] * 500.0).round() as i32,
                (plane[1] * 500.0).round() as i32,
                (plane[2] * 500.0).round() as i32,
                (plane[3] * 2.0).round() as i32,
            ];
            let walls = &mut self.tree.walls;
            let number = *self.known.entry(key).or_insert_with(|| {
                walls.push(Wall { plane, area: 0.0 });
                walls.len() as u32 - 1
            });
            walls[number as usize].area += area;
            self.tree.numbers.push(number);
        }
        self.piece(sides.into_iter(), corners, first);
    }

    pub fn piece(
        &mut self,
        sides: impl Iterator<Item = ([f32; 4], u8, f32)>,
        corners: &[Vec3],
        walls: u32,
    ) {
        let first = self.tree.planes.len() as u32;
        let mut count = 0;
        for (plane, matter, _) in sides {
            if count % 4 == 0 {
                // What is left over is behind any line.
                self.tree
                    .planes
                    .push(Four([[0.0; 4], [0.0; 4], [0.0; 4], [1.0; 4]]));
                self.tree.matters.extend([matter; 4]);
            }
            let (four, place) = ((first + count / 4) as usize, (count % 4) as usize);
            for (row, x) in self.tree.planes[four].0.iter_mut().zip(plane) {
                row[place] = x;
            }
            self.tree.matters[four * 4 + place] = matter;
            count += 1;
        }
        self.tree.items.push(self.tree.shapes.len() as u32);
        self.tree.shapes.push(Shape {
            first,
            count,
            walls,
        });
        self.bounds.push(Bounds::around(corners));
    }

    pub fn triangle(&mut self, corners: [Vec3; 3], matter: u8) {
        let [a, b, c] = corners;
        self.tree
            .items
            .push(self.tree.triangles.len() as u32 | TRIANGLE);
        self.tree.triangles.push(Triangle {
            corner: a,
            sides: [less(b, a), less(c, a)],
            matter,
        });
        self.bounds.push(Bounds::around(&corners));
    }

    pub fn build(mut self) -> Tree {
        let mut order: Vec<u32> = (0..self.bounds.len() as u32).collect();
        if !order.is_empty() {
            let count = order.len();
            fork(&mut self.tree.nodes, &self.bounds, &mut order, 0, count);
        }
        let items = &self.tree.items;
        self.tree.items = order.iter().map(|&i| items[i as usize]).collect();
        self.tree
    }
}

// Where to part a group so that lines meet as few boxes as possible.
fn part(bounds: &[Bounds], order: &mut [u32]) -> Option<usize> {
    if order.len() <= IN_LEAF {
        return None;
    }
    let mut middles = Bounds::NONE;
    for &i in order.iter() {
        let one = &bounds[i as usize];
        middles = middles.with(std::array::from_fn(|axis| one.middle(axis)));
    }
    let wide = less(middles.high, middles.low);
    let bin = |i: u32, axis: usize| {
        let part = (bounds[i as usize].middle(axis) - middles.low[axis]) / wide[axis];
        ((part * BINS as f32) as usize).min(BINS - 1)
    };
    let mut best = (f32::INFINITY, 0, 0);
    for axis in (0..3).filter(|&axis| wide[axis] > 1e-3) {
        let mut bins = [(Bounds::NONE, 0usize); BINS];
        for &i in order.iter() {
            let bin = &mut bins[bin(i, axis)];
            *bin = (bin.0.and(&bounds[i as usize]), bin.1 + 1);
        }
        let mut after = [0.0; BINS];
        let mut sum = (Bounds::NONE, 0);
        for i in (1..BINS).rev() {
            if bins[i].1 > 0 {
                sum = (sum.0.and(&bins[i].0), sum.1 + bins[i].1);
            }
            after[i] = if sum.1 == 0 {
                0.0
            } else {
                sum.0.surface() * sum.1 as f32
            };
        }
        let mut sum = (Bounds::NONE, 0);
        for i in 0..BINS - 1 {
            if bins[i].1 > 0 {
                sum = (sum.0.and(&bins[i].0), sum.1 + bins[i].1);
            }
            if sum.1 == 0 || sum.1 == order.len() {
                continue;
            }
            let cost = sum.0.surface() * sum.1 as f32 + after[i + 1];
            if cost < best.0 {
                best = (cost, i, axis);
            }
        }
    }
    if !best.0.is_finite() {
        return Some(order.len() / 2);
    }
    let mut left = 0;
    for i in 0..order.len() {
        if bin(order[i], best.2) <= best.1 {
            order.swap(i, left);
            left += 1;
        }
    }
    Some(left)
}

fn fork(
    nodes: &mut Vec<Node>,
    bounds: &[Bounds],
    order: &mut [u32],
    from: usize,
    to: usize,
) -> u32 {
    let mut groups = vec![(from, to)];
    let size = |order: &[u32], (from, to): (usize, usize)| {
        let all = order[from..to].iter();
        let around = all.fold(Bounds::NONE, |sum, &i| sum.and(&bounds[i as usize]));
        around.surface()
    };
    // Parts the largest group until there are four.
    while groups.len() < 4 {
        let several = (0..groups.len()).filter(|&i| groups[i].1 - groups[i].0 > IN_LEAF);
        let largest =
            several.max_by(|&a, &b| size(order, groups[a]).total_cmp(&size(order, groups[b])));
        let Some(largest) = largest else { break };
        let (from, to) = groups[largest];
        let Some(left) = part(bounds, &mut order[from..to]) else {
            break;
        };
        groups[largest] = (from, from + left);
        groups.push((from + left, to));
    }
    let own = nodes.len();
    nodes.push(Node {
        ends: [[[f32::INFINITY; 4]; 3], [[f32::NEG_INFINITY; 4]; 3]],
        next: [LEAF; 4],
    });
    for (i, &(from, to)) in groups.iter().enumerate() {
        let around = order[from..to]
            .iter()
            .fold(Bounds::NONE, |sum, &k| sum.and(&bounds[k as usize]));
        for axis in 0..3 {
            // A little larger, for what lies flat in its box.
            nodes[own].ends[0][axis][i] = around.low[axis] - 0.01;
            nodes[own].ends[1][axis][i] = around.high[axis] + 0.01;
        }
        nodes[own].next[i] = if to - from <= IN_LEAF {
            LEAF | ((to - from) as u32) << COUNT_AT | from as u32
        } else {
            fork(nodes, bounds, order, from, to)
        };
    }
    own as u32
}

// Where a line goes into a convex shape and out again, and through which plane.
fn through(planes: &[[f32; 4]], from: Vec3, way: Vec3, limit: f32) -> Option<(f32, f32, usize)> {
    let (mut enters, mut leaves, mut side) = (f32::NEG_INFINITY, f32::INFINITY, usize::MAX);
    for (i, plane) in planes.iter().enumerate() {
        let normal = [plane[0], plane[1], plane[2]];
        let over = dot(normal, from) - plane[3];
        let slope = dot(normal, way);
        if slope.abs() < 1e-7 {
            if over > 0.0 {
                return None;
            }
            continue;
        }
        let at = -over / slope;
        if slope < 0.0 {
            if at > enters {
                (enters, side) = (at, i);
            }
        } else if at < leaves {
            leaves = at;
        }
        if enters > leaves || enters > limit || leaves < 0.0 {
            return None;
        }
    }
    Some((enters, leaves, side))
}

// The same for four planes at a time, without telling which.
fn through_fours(fours: &[Four], from: Vec3, way: Vec3, limit: f32) -> Option<(f32, f32)> {
    // SSE is part of what the module is built for.
    unsafe {
        let from = from.map(|x| _mm_set1_ps(x));
        let way = way.map(|x| _mm_set1_ps(x));
        let (none, small) = (_mm_set1_ps(0.0), _mm_set1_ps(1e-7));
        let mut enters = _mm_set1_ps(f32::MIN);
        let mut leaves = _mm_set1_ps(f32::MAX);
        for four in fours {
            let [x, y, z, d] = [0, 1, 2, 3].map(|i| _mm_load_ps(four.0[i].as_ptr()));
            let across = |v: &[__m128; 3]| {
                let xy = _mm_add_ps(_mm_mul_ps(x, v[0]), _mm_mul_ps(y, v[1]));
                _mm_add_ps(xy, _mm_mul_ps(z, v[2]))
            };
            let over = _mm_sub_ps(across(&from), d);
            let slope = across(&way);
            let into = _mm_cmplt_ps(slope, _mm_sub_ps(none, small));
            let out = _mm_cmpgt_ps(slope, small);
            let beside = _mm_andnot_ps(_mm_or_ps(into, out), _mm_cmpgt_ps(over, none));
            if _mm_movemask_ps(beside) != 0 {
                return None;
            }
            let at = _mm_div_ps(_mm_sub_ps(none, over), slope);
            let far = _mm_set1_ps(f32::MAX);
            let entered = _mm_or_ps(
                _mm_and_ps(into, at),
                _mm_andnot_ps(into, _mm_sub_ps(none, far)),
            );
            let left = _mm_or_ps(_mm_and_ps(out, at), _mm_andnot_ps(out, far));
            enters = _mm_max_ps(enters, entered);
            leaves = _mm_min_ps(leaves, left);
        }
        let (mut near, mut far) = ([0.0f32; 4], [0.0f32; 4]);
        _mm_storeu_ps(near.as_mut_ptr(), enters);
        _mm_storeu_ps(far.as_mut_ptr(), leaves);
        let enters = near[0].max(near[1]).max(near[2].max(near[3]));
        let leaves = far[0].min(far[1]).min(far[2].min(far[3]));
        (enters <= leaves && enters <= limit && leaves >= 0.0).then_some((enters, leaves))
    }
}

impl Triangle {
    fn meets(&self, from: Vec3, way: Vec3) -> Option<f32> {
        let [u, v] = self.sides;
        let p = cross(way, v);
        let across = dot(u, p);
        if across.abs() < 1e-8 {
            return None;
        }
        let across = 1.0 / across;
        let t = less(from, self.corner);
        let a = dot(t, p) * across;
        if !(0.0..=1.0).contains(&a) {
            return None;
        }
        let q = cross(t, u);
        let b = dot(way, q) * across;
        if b < 0.0 || a + b > 1.0 {
            return None;
        }
        Some(dot(v, q) * across)
    }
}

impl Tree {
    fn fours(&self, item: u32) -> &[Four] {
        let shape = self.shapes[item as usize];
        &self.planes[shape.first as usize..][..shape.count.div_ceil(4) as usize]
    }

    // Through which side of a shape a line goes in, and which plane that is.
    fn side(&self, item: u32, from: Vec3, way: Vec3) -> (usize, [f32; 4]) {
        let mut found = (f32::NEG_INFINITY, 0, [0.0, 0.0, 1.0, 0.0]);
        let fours = self.fours(item);
        for i in 0..self.shapes[item as usize].count as usize {
            let plane = fours[i / 4].0.map(|row| row[i % 4]);
            let normal = [plane[0], plane[1], plane[2]];
            let slope = dot(normal, way);
            let at = (plane[3] - dot(normal, from)) / slope;
            if slope < -1e-7 && at > found.0 {
                found = (at, i, plane);
            }
        }
        (found.1, found.2)
    }

    // Shows each thing whose box the line meets, the near ones mostly first.
    // `look` may shorten the line, and ends it all with false.
    fn walk(&self, from: Vec3, way: Vec3, limit: f32, mut look: impl FnMut(u32, &mut f32) -> bool) {
        if self.nodes.is_empty() {
            return;
        }
        let mut limit = limit;
        let turn = way.map(|x| {
            1.0 / if x.abs() < 1e-9 {
                1e-9f32.copysign(x)
            } else {
                x
            }
        });
        let back = turn.map(|x| usize::from(x < 0.0));
        let mut open = [(0u32, 0.0f32); 96];
        let mut count = 1;
        while count > 0 {
            count -= 1;
            let (next, near) = open[count];
            if near > limit {
                continue;
            }
            if next & LEAF != 0 {
                let first = (next & FIRST) as usize;
                let items = (next >> COUNT_AT & 15) as usize;
                for &item in &self.items[first..first + items] {
                    if !look(item, &mut limit) {
                        return;
                    }
                }
                continue;
            }
            let node = &self.nodes[next as usize];
            let mut nears = [0.0f32; 4];
            // SSE is part of what the module is built for.
            let mask = unsafe {
                let mut enter = _mm_set1_ps(0.0);
                let mut leave = _mm_set1_ps(limit);
                for axis in 0..3 {
                    let origin = _mm_set1_ps(from[axis]);
                    let turn = _mm_set1_ps(turn[axis]);
                    let low = _mm_load_ps(node.ends[back[axis]][axis].as_ptr());
                    let high = _mm_load_ps(node.ends[1 - back[axis]][axis].as_ptr());
                    enter = _mm_max_ps(_mm_mul_ps(_mm_sub_ps(low, origin), turn), enter);
                    leave = _mm_min_ps(_mm_mul_ps(_mm_sub_ps(high, origin), turn), leave);
                }
                _mm_storeu_ps(nears.as_mut_ptr(), enter);
                let hit = _mm_cmple_ps(enter, leave);
                _mm_movemask_ps(_mm_and_ps(hit, hit)) as u32
            };
            let start = count;
            for (i, &near) in nears.iter().enumerate() {
                if mask & 1 << i == 0 || count >= open.len() {
                    continue;
                }
                // The nearest is looked at first, so it goes on top.
                let mut at = count;
                while at > start && open[at - 1].1 < near {
                    open[at] = open[at - 1];
                    at -= 1;
                }
                open[at] = (node.next[i], near);
                count += 1;
            }
        }
    }

    pub fn first(&self, from: Vec3, way: Vec3, limit: f32) -> Option<Hit> {
        let mut found = None;
        self.walk(from, way, limit, |item, limit| {
            if item & TRIANGLE != 0 {
                let index = item & !TRIANGLE;
                if let Some(at) = self.triangles[index as usize].meets(from, way)
                    && at > 0.0
                    && at < *limit
                {
                    *limit = at;
                    found = Some(item);
                }
                return true;
            }
            if let Some((at, _)) = through_fours(self.fours(item), from, way, *limit)
                && at > 0.0
                && at < *limit
            {
                *limit = at;
                found = Some(item);
            }
            true
        });
        let item = found?;
        if item & TRIANGLE != 0 {
            let triangle = &self.triangles[(item & !TRIANGLE) as usize];
            let normal = unit(cross(triangle.sides[0], triangle.sides[1]));
            let facing = if dot(normal, way) > 0.0 {
                normal.map(|x| -x)
            } else {
                normal
            };
            return Some(Hit {
                distance: triangle.meets(from, way)?,
                normal: facing,
                matter: triangle.matter,
                wall: NO_PLANE,
            });
        }
        let shape = self.shapes[item as usize];
        let (side, plane) = self.side(item, from, way);
        let normal = [plane[0], plane[1], plane[2]];
        Some(Hit {
            distance: (plane[3] - dot(normal, from)) / dot(normal, way),
            normal,
            matter: self.matters[shape.first as usize * 4 + side],
            wall: match shape.walls {
                NO_PLANE => NO_PLANE,
                first => self.numbers[first as usize + side],
            },
        })
    }

    pub fn blocked(&self, from: Vec3, way: Vec3, limit: f32) -> bool {
        let mut hit = false;
        self.walk(from, way, limit, |item, limit| {
            hit = if item & TRIANGLE != 0 {
                let meets = self.triangles[(item & !TRIANGLE) as usize].meets(from, way);
                meets.is_some_and(|at| at > 0.0 && at < *limit)
            } else {
                let crosses = through_fours(self.fours(item), from, way, *limit);
                crosses.is_some_and(|(at, _)| at > 0.0)
            };
            !hit
        });
        hit
    }

    // Everything the line goes through. Ground has no other side, so it counts
    // as thick as it is until the line comes out of it again.
    pub fn crossings(&self, from: Vec3, way: Vec3, limit: f32, found: &mut Vec<Crossing>) {
        let mut ground: Vec<(f32, u8)> = Vec::new();
        self.walk(from, way, limit, |item, _| {
            if item & TRIANGLE != 0 {
                let triangle = &self.triangles[(item & !TRIANGLE) as usize];
                if let Some(at) = triangle
                    .meets(from, way)
                    .filter(|at| (0.0..limit).contains(at))
                {
                    ground.push((at, triangle.matter));
                }
                return true;
            }
            if let Some((enters, leaves)) = through_fours(self.fours(item), from, way, limit)
                && leaves > 0.0
            {
                let first = self.shapes[item as usize].first as usize * 4;
                found.push(Crossing {
                    enters: enters.max(0.0),
                    leaves: leaves.min(limit),
                    matter: self.matters[first + self.side(item, from, way).0],
                });
            }
            true
        });
        ground.sort_by(|a, b| a.0.total_cmp(&b.0));
        // One line can meet the edge between two triangles.
        ground.dedup_by(|a, b| (a.0 - b.0).abs() < 0.5);
        for pair in ground.chunks(2) {
            found.push(Crossing {
                enters: pair[0].0,
                leaves: pair.get(1).map_or(pair[0].0 + 40.0, |out| out.0),
                matter: pair[0].1,
            });
        }
    }
}

/// Something that moves: a door, a lift, a train.
#[derive(Clone)]
pub(crate) struct Mover {
    pub stand: Stand,
    pub pieces: Arc<Vec<Piece>>,
    middle: Vec3,
    reach: f32,
}

impl Mover {
    pub fn new(stand: Stand, pieces: Arc<Vec<Piece>>) -> Self {
        let bounds = pieces.iter().fold(Bounds::NONE, |sum, piece| {
            sum.and(&Bounds::around(&piece.corners))
        });
        let middle = std::array::from_fn(|axis| bounds.middle(axis));
        Self {
            middle: along(stand.out(middle), stand.origin, 1.0),
            reach: 0.5 * length(less(bounds.high, bounds.low)) + 0.1,
            stand,
            pieces,
        }
    }

    fn near(&self, from: Vec3, way: Vec3, limit: f32) -> bool {
        let to = less(self.middle, from);
        let at = dot(to, way).min(limit).max(0.0);
        let off = less(to, way.map(|x| x * at));
        dot(off, off) <= self.reach * self.reach
    }

    fn local(&self, from: Vec3, way: Vec3) -> (Vec3, Vec3) {
        (
            self.stand.back(less(from, self.stand.origin)),
            self.stand.back(way),
        )
    }
}

/// All there is at one moment.
#[derive(Clone)]
pub(crate) struct Scene {
    pub map: Arc<super::map::Map>,
    pub movers: Vec<Mover>,
}

impl Scene {
    pub fn first(&self, from: Vec3, way: Vec3, limit: f32) -> Option<Hit> {
        let mut found = self.map.still.first(from, way, limit);
        let mut limit = found.map_or(limit, |hit| hit.distance);
        for mover in &self.movers {
            if !mover.near(from, way, limit) {
                continue;
            }
            let (start, there) = mover.local(from, way);
            for piece in mover.pieces.iter() {
                if let Some((at, _, side)) = through(&piece.planes, start, there, limit)
                    && at > 0.0
                    && at < limit
                {
                    limit = at;
                    let [x, y, z, _] = piece.planes[side];
                    found = Some(Hit {
                        distance: at,
                        normal: mover.stand.out([x, y, z]),
                        matter: piece.matter,
                        wall: NO_PLANE,
                    });
                }
            }
        }
        found
    }

    // Whether nothing stands between two points.
    pub fn clear(&self, from: Vec3, to: Vec3) -> bool {
        let way = less(to, from);
        let far = length(way);
        if far < 0.1 {
            return true;
        }
        let way = way.map(|x| x / far);
        let limit = far - 0.05;
        if self.map.still.blocked(from, way, limit) {
            return false;
        }
        !self.movers.iter().any(|mover| {
            mover.near(from, way, limit) && {
                let (start, there) = mover.local(from, way);
                let hits = |piece: &Piece| through(&piece.planes, start, there, limit);
                let mut hits = mover.pieces.iter().filter_map(hits);
                hits.any(|(at, ..)| at > 0.0)
            }
        })
    }

    pub fn crossings(&self, from: Vec3, to: Vec3, found: &mut Vec<Crossing>) {
        found.clear();
        let way = less(to, from);
        let far = length(way).max(0.01);
        let way = way.map(|x| x / far);
        self.map.still.crossings(from, way, far, found);
        for mover in &self.movers {
            if !mover.near(from, way, far) {
                continue;
            }
            let (start, there) = mover.local(from, way);
            for piece in mover.pieces.iter() {
                if let Some((enters, leaves, _)) = through(&piece.planes, start, there, far)
                    && leaves > 0.0
                {
                    found.push(Crossing {
                        enters: enters.max(0.0),
                        leaves: leaves.min(far),
                        matter: piece.matter,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::talk::dsp::Random;

    // A box from corner to corner.
    pub(crate) fn block(low: Vec3, high: Vec3, matter: u8) -> Piece {
        let mut planes = Vec::new();
        for axis in 0..3 {
            let mut plane = [0.0; 4];
            plane[axis] = -1.0;
            plane[3] = -low[axis];
            planes.push(plane);
            let mut plane = [0.0; 4];
            plane[axis] = 1.0;
            plane[3] = high[axis];
            planes.push(plane);
        }
        let corners = (0..8)
            .map(|k| {
                std::array::from_fn(|axis| {
                    if k >> axis & 1 == 0 {
                        low[axis]
                    } else {
                        high[axis]
                    }
                })
            })
            .collect();
        Piece {
            planes,
            corners,
            matter,
        }
    }

    pub(crate) fn add(world: &mut Builder, piece: &Piece) {
        let sides = piece.planes.iter().map(|&plane| (plane, piece.matter, 1e6));
        world.wall(sides, &piece.corners);
    }

    #[test]
    fn the_tree_finds_what_a_search_of_everything_finds() {
        let mut random = Random::new(11);
        let mut world = Builder::default();
        let mut pieces = Vec::new();
        for _ in 0..300 {
            let low: Vec3 = std::array::from_fn(|_| random.even() * 500.0);
            let high = std::array::from_fn(|i| low[i] + 5.0 + random.part() * 60.0);
            let piece = block(low, high, 5);
            add(&mut world, &piece);
            pieces.push(piece);
        }
        let mut triangles = Vec::new();
        for _ in 0..300 {
            let a: Vec3 = std::array::from_fn(|_| random.even() * 500.0);
            let b = std::array::from_fn(|i| a[i] + random.even() * 80.0);
            let c = std::array::from_fn(|i| a[i] + random.even() * 80.0);
            world.triangle([a, b, c], 7);
            triangles.push(Triangle {
                corner: a,
                sides: [less(b, a), less(c, a)],
                matter: 7,
            });
        }
        let tree = world.build();
        let mut hits = 0;
        for _ in 0..3000 {
            let from: Vec3 = std::array::from_fn(|_| random.even() * 600.0);
            let way = unit(std::array::from_fn(|_| random.even()));
            let limit = 700.0;
            let shapes = pieces.iter().filter_map(|piece| {
                let (at, ..) = through(&piece.planes, from, way, limit)?;
                (at > 0.0).then_some(at)
            });
            let others = triangles.iter().filter_map(|t| t.meets(from, way));
            let wanted = shapes
                .chain(others.filter(|&at| at > 0.0 && at < limit))
                .min_by(f32::total_cmp);
            let got = tree.first(from, way, limit).map(|hit| hit.distance);
            match (wanted, got) {
                (Some(a), Some(b)) => assert!((a - b).abs() < 0.05, "{a} {b}"),
                (None, None) => {}
                other => panic!("{other:?}"),
            }
            assert_eq!(tree.blocked(from, way, limit), wanted.is_some());
            hits += usize::from(wanted.is_some());
        }
        assert!(hits > 500);
    }

    #[test]
    fn a_door_is_in_the_way_only_while_it_is_shut() {
        let scene = |yaw: f32| Scene {
            map: Arc::default(),
            movers: vec![Mover::new(
                Stand::new([100.0, -50.0, 0.0], [0.0, yaw, 0.0]),
                Arc::new(vec![block([-2.0, 0.0, 0.0], [2.0, 100.0, 90.0], 9)]),
            )],
        };
        let (from, to) = ([0.0, 0.0, 50.0], [300.0, 0.0, 50.0]);
        let ahead = [1.0, 0.0, 0.0];
        let shut = scene(0.0);
        let hit = shut.first(from, ahead, 1000.0).expect("the door");
        assert!((hit.distance - 98.0).abs() < 0.01 && hit.matter == 9);
        assert!((hit.normal[0] + 1.0).abs() < 1e-3);
        let mut found = Vec::new();
        shut.crossings(from, to, &mut found);
        assert!(found.len() == 1 && (found[0].leaves - 102.0).abs() < 0.01);
        assert!(!shut.clear(from, to) && scene(-90.0).clear(from, to));
        // A line that ends before it begins meets nothing.
        for limit in [-5.7, 0.0, f32::NAN] {
            assert!(shut.first(from, ahead, limit).is_none());
        }
    }

    #[test]
    fn a_line_counts_what_it_goes_through() {
        let mut world = Builder::default();
        add(
            &mut world,
            &block([10.0, -50.0, -50.0], [14.0, 50.0, 50.0], 5),
        );
        add(
            &mut world,
            &block([30.0, -50.0, -50.0], [40.0, 50.0, 50.0], 9),
        );
        let tree = world.build();
        let mut found = Vec::new();
        tree.crossings([0.0; 3], [1.0, 0.0, 0.0], 100.0, &mut found);
        found.sort_by(|a, b| a.enters.total_cmp(&b.enters));
        let thick: Vec<_> = found
            .iter()
            .map(|c| (c.leaves - c.enters, c.matter))
            .collect();
        assert_eq!(thick, [(4.0, 5), (10.0, 9)]);
        let hit = tree.first([0.0; 3], [1.0, 0.0, 0.0], 100.0).unwrap();
        assert_eq!(
            (hit.distance, hit.normal, hit.matter),
            (10.0, [-1.0, 0.0, 0.0], 5)
        );
        assert_eq!(tree.walls[hit.wall as usize].plane, [-1.0, 0.0, 0.0, -10.0]);
        // From inside the first one, only the second is in the way.
        let hit = tree
            .first([12.0, 0.0, 0.0], [1.0, 0.0, 0.0], 100.0)
            .unwrap();
        assert_eq!(hit.distance, 18.0);
    }
}
