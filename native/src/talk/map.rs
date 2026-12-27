//! Everything in a map that sound can bounce off or go through, read from the
//! map's own file: walls, ground, and the solid shapes of the things in it.

use super::files::{Files, Part, f32_at, i32_at, u16_at};
use super::hulls::{self, Piece, Vec3};
use super::matter;
use super::trace::{Builder, NO_PLANE, Tree};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

const ENDINGS: [&str; 3] = ["bsp", "vmt", "phy"];
// What stops sound: solid things, windows and water. Gratings do not.
const SOLID: i32 = 1 | 2 | 0x20;
const WATER: i32 = 0x20;

// Parts of the file.
const PLANES: usize = 1;
const TEXTURES: usize = 2;
const CORNERS: usize = 3;
const NODES: usize = 5;
const TEXTURE_USES: usize = 6;
const FACES: usize = 7;
const LEAVES: usize = 10;
const EDGES: usize = 12;
const EDGE_LIST: usize = 13;
const MODELS: usize = 14;
const LEAF_BRUSHES: usize = 17;
const BRUSHES: usize = 18;
const SIDES: usize = 19;
const DISPLACED: usize = 26;
const DISPLACED_CORNERS: usize = 33;
const OTHERS: usize = 35;
const CARRIED: usize = 40;
const NAMES: usize = 43;
const NAME_LIST: usize = 44;
// "sprp", the things that never move.
const PROPS: i32 = 0x7370_7270;
const SOLID_PROP: u8 = 6;

#[derive(Default)]
pub(crate) struct Map {
    // What stands still, and what each moving part of the map is made of.
    pub still: Tree,
    pub parts: Vec<Arc<Vec<Piece>>>,
    // Water one can be in.
    pub waters: Vec<Vec<[f32; 4]>>,
}

/// The shapes of models, each in its own place.
pub(crate) struct Models {
    files: Files,
    known: HashMap<String, Arc<Vec<Piece>>>,
}

impl Models {
    pub fn get(&mut self, name: &str) -> Arc<Vec<Piece>> {
        let name = name.to_ascii_lowercase().replace('\\', "/");
        let files = &self.files;
        let known = self.known.entry(name).or_insert_with_key(|name| {
            let path = format!("{}.phy", name.strip_suffix(".mdl").unwrap_or(name));
            let solids = files.read(&path).and_then(|data| hulls::read(&data, name));
            Arc::new(solids.unwrap_or_default().concat())
        });
        known.clone()
    }
}

struct Reader {
    part: Part,
    list: Vec<(usize, usize)>,
}

impl Reader {
    fn new(mut part: Part) -> Option<Self> {
        let head = part.read(0, 8 + 64 * 16)?;
        if &head[..4] != b"VBSP" {
            return None;
        }
        let list = (0..64)
            .map(|i| {
                let at = |k: usize| i32_at(&head, 8 + 16 * i + k).unwrap_or(0).max(0) as usize;
                (at(0), at(4))
            })
            .collect();
        Some(Self { part, list })
    }

    fn lump(&mut self, index: usize) -> Vec<u8> {
        let (at, length) = self.list[index];
        self.part.read(at, length).unwrap_or_default()
    }
}

fn vec3(data: &[u8], at: usize) -> Option<Vec3> {
    Some([
        f32_at(data, at)?,
        f32_at(data, at + 4)?,
        f32_at(data, at + 8)?,
    ])
}

fn text(data: &[u8], at: usize) -> &str {
    let rest = data.get(at..).unwrap_or_default();
    let end = rest
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(rest.len());
    std::str::from_utf8(&rest[..end]).unwrap_or_default()
}

// Textures lit by the map's own reflections carry its name and a place.
fn plain_name(name: &str) -> String {
    let name = name.to_ascii_lowercase().replace('\\', "/");
    let Some(rest) = name
        .strip_prefix("maps/")
        .and_then(|rest| rest.split_once('/'))
    else {
        return name;
    };
    let mut rest = rest.1;
    for _ in 0..3 {
        match rest.rsplit_once('_') {
            Some((front, number)) if number.parse::<i32>().is_ok() => rest = front,
            _ => return name,
        }
    }
    rest.to_string()
}

fn surface_word(files: &Files, texture: &str) -> Option<String> {
    let mut name = format!("materials/{texture}.vmt");
    // One can point at another.
    for _ in 0..3 {
        let data = files.read(&name)?;
        let text = String::from_utf8_lossy(&data).to_ascii_lowercase();
        let after = |key: &str| {
            let rest = &text[text.find(key)? + key.len()..];
            let rest = rest.trim_start_matches(['"', ' ', '\t', '\r', '\n']);
            let end = rest.find(['"', '\r', '\n', ' ', '\t'])?;
            Some(rest[..end].to_string())
        };
        if let Some(word) = after("$surfaceprop\"").or_else(|| after("$surfaceprop ")) {
            return Some(word);
        }
        name = after("include\"").or_else(|| after("include "))?;
    }
    None
}

/// The things that never move, and how they stand.
fn turned(angles: Vec3) -> [Vec3; 3] {
    let [(sp, cp), (sy, cy), (sr, cr)] = angles.map(|angle| angle.to_radians().sin_cos());
    [
        [cp * cy, sr * sp * cy - cr * sy, cr * sp * cy + sr * sy],
        [cp * sy, sr * sp * sy + cr * cy, cr * sp * sy - sr * cy],
        [-sp, sr * cp, cr * cp],
    ]
}

/// Where something is and how it is turned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stand {
    pub origin: Vec3,
    axes: [Vec3; 3],
}

impl Stand {
    pub fn new(origin: Vec3, angles: Vec3) -> Self {
        Self {
            origin,
            axes: turned(angles),
        }
    }

    pub fn out(&self, v: Vec3) -> Vec3 {
        std::array::from_fn(|i| (0..3).map(|k| self.axes[i][k] * v[k]).sum())
    }

    pub fn back(&self, v: Vec3) -> Vec3 {
        std::array::from_fn(|i| (0..3).map(|k| self.axes[k][i] * v[k]).sum())
    }

    fn place(&self, v: Vec3) -> Vec3 {
        let v = self.out(v);
        std::array::from_fn(|i| v[i] + self.origin[i])
    }

    fn piece(&self, piece: &Piece) -> Piece {
        let planes = piece.planes.iter().map(|p| {
            let n = self.out([p[0], p[1], p[2]]);
            let along: f32 = (0..3).map(|i| n[i] * self.origin[i]).sum();
            [n[0], n[1], n[2], p[3] + along]
        });
        Piece {
            planes: planes.collect(),
            corners: piece
                .corners
                .iter()
                .map(|&corner| self.place(corner))
                .collect(),
            matter: piece.matter,
        }
    }
}

// The face of a convex shape on one of its planes.
fn outline(planes: &[[f32; 4]], own: usize) -> Vec<Vec3> {
    let [a, b, c, d] = planes[own];
    let side: Vec3 = if c.abs() > 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let across = |u: Vec3, v: Vec3| -> Vec3 {
        [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ]
    };
    let normal = [a, b, c];
    let mut u = across(side, normal);
    let length = u.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    u = u.map(|x| x / length);
    let v = across(normal, u);
    const FAR: f32 = 60_000.0;
    let mut corners: Vec<Vec3> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|(s, t)| std::array::from_fn(|i| normal[i] * d + (u[i] * s + v[i] * t) * FAR))
        .to_vec();
    for (i, plane) in planes.iter().enumerate() {
        if i == own || corners.is_empty() {
            continue;
        }
        let over = |p: &Vec3| p[0] * plane[0] + p[1] * plane[1] + p[2] * plane[2] - plane[3];
        let mut kept = Vec::with_capacity(corners.len() + 1);
        for k in 0..corners.len() {
            let (p, q) = (corners[k], corners[(k + 1) % corners.len()]);
            let (s, t) = (over(&p), over(&q));
            if s <= 0.01 {
                kept.push(p);
            }
            if (s > 0.01) != (t > 0.01) && (s - t).abs() > 1e-6 {
                let part = s / (s - t);
                kept.push(std::array::from_fn(|i| p[i] + (q[i] - p[i]) * part));
            }
        }
        corners = kept;
    }
    corners
}

fn area(corners: &[Vec3]) -> f32 {
    let mut sum = [0.0f32; 3];
    for k in 2..corners.len() {
        let [p, q]: [Vec3; 2] =
            [k - 1, k].map(|k| std::array::from_fn(|i| corners[k][i] - corners[0][i]));
        sum[0] += p[1] * q[2] - p[2] * q[1];
        sum[1] += p[2] * q[0] - p[0] * q[2];
        sum[2] += p[0] * q[1] - p[1] * q[0];
    }
    0.5 * sum.iter().map(|x| x * x).sum::<f32>().sqrt()
}

struct Brushes {
    planes: Vec<u8>,
    list: Vec<u8>,
    sides: Vec<u8>,
    matters: Vec<u8>,
}

struct Brush {
    contents: i32,
    // Each plane with what its side is made of.
    sides: Vec<([f32; 4], u8)>,
}

impl Brushes {
    fn get(&self, index: usize) -> Option<Brush> {
        let at = index * 12;
        let first = i32_at(&self.list, at)? as usize;
        let count = i32_at(&self.list, at + 4)?.clamp(0, 256) as usize;
        let contents = i32_at(&self.list, at + 8)?;
        let mut sides = Vec::with_capacity(count);
        for side in first..first + count {
            let at = side * 8;
            // Extra planes around the corners, for boxes that slide along.
            if *self.sides.get(at + 6)? != 0 {
                continue;
            }
            let plane = usize::from(u16_at(&self.sides, at)?) * 20;
            let normal = vec3(&self.planes, plane)?;
            let distance = f32_at(&self.planes, plane + 12)?;
            let texture = usize::from(u16_at(&self.sides, at + 2)?);
            let matter = self.matters.get(texture).copied();
            let plane = [normal[0], normal[1], normal[2], distance];
            sides.push((plane, matter.unwrap_or(matter::CONCRETE)));
        }
        Some(Brush { contents, sides })
    }
}

// The brushes in one of the map's trees.
fn members(nodes: &[u8], leaves: &[u8], brushes: &[u8], root: i32) -> Vec<usize> {
    let mut found = Vec::new();
    let mut open = vec![root];
    let mut left = nodes.len() / 32 + leaves.len() / 32 + 2;
    while let Some(node) = open.pop() {
        left = left.saturating_sub(1);
        if left == 0 {
            break;
        }
        if node >= 0 {
            for at in [4, 8] {
                open.extend(i32_at(nodes, node as usize * 32 + at));
            }
            continue;
        }
        let at = (-1 - node) as usize * 32;
        let (Some(first), Some(count)) = (u16_at(leaves, at + 24), u16_at(leaves, at + 26)) else {
            continue;
        };
        for i in usize::from(first)..usize::from(first) + usize::from(count) {
            found.extend(u16_at(brushes, 2 * i).map(usize::from));
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

impl Map {
    // `folders` are where the game looks, with the first of them winning.
    pub fn load(name: &str, folders: Vec<PathBuf>) -> Option<(Self, Models)> {
        let mut files = Files::open(folders, &ENDINGS);
        let path = format!("maps/{name}.bsp");
        let mut map = Reader::new(files.part(&path)?)?;
        let (at, length) = map.list[CARRIED];
        files.carried(&map.part, &path, at, length, &ENDINGS[1..]);

        let matters = textures(&mut map, &files);
        let brushes = Brushes {
            planes: map.lump(PLANES),
            list: map.lump(BRUSHES),
            sides: map.lump(SIDES),
            matters: matters.clone(),
        };
        let (nodes, leaves) = (map.lump(NODES), map.lump(LEAVES));
        let (leaf_brushes, models) = (map.lump(LEAF_BRUSHES), map.lump(MODELS));
        let mut world = Builder::default();
        let mut waters = Vec::new();
        let mut parts = Vec::new();
        for model in 0..models.len() / 48 {
            let root = i32_at(&models, model * 48 + 36)?;
            let mut pieces = Vec::new();
            for index in members(&nodes, &leaves, &leaf_brushes, root) {
                let Some(brush) = brushes.get(index) else {
                    continue;
                };
                if brush.contents & SOLID == 0 || brush.sides.len() < 4 {
                    continue;
                }
                let planes: Vec<[f32; 4]> = brush.sides.iter().map(|side| side.0).collect();
                let faces: Vec<Vec<Vec3>> = (0..planes.len())
                    .map(|side| outline(&planes, side))
                    .collect();
                let corners: Vec<Vec3> = faces.iter().flatten().copied().collect();
                if corners.is_empty() {
                    continue;
                }
                let water = brush.contents & WATER != 0;
                if model == 0 {
                    if water {
                        waters.push(planes.clone());
                    }
                    let sides = brush
                        .sides
                        .iter()
                        .zip(&faces)
                        .map(|(&(plane, matter), face)| {
                            let matter = if water { matter::WATER } else { matter };
                            (plane, matter, area(face))
                        });
                    world.wall(sides, &corners);
                } else {
                    // The most of it is what the whole is made of.
                    let largest = brush
                        .sides
                        .iter()
                        .zip(&faces)
                        .max_by(|a, b| area(a.1).total_cmp(&area(b.1)));
                    pieces.push(Piece {
                        planes,
                        corners,
                        matter: largest.map_or(matter::CONCRETE, |(side, _)| side.1),
                    });
                }
            }
            if model > 0 {
                parts.push(Arc::new(pieces));
            }
        }
        ground(&mut map, &matters, &mut world);
        let mut shapes = Models {
            files,
            known: HashMap::new(),
        };
        props(&mut map, &mut shapes, &mut world);
        let still = world.build();
        let map = Self {
            still,
            parts,
            waters,
        };
        Some((map, shapes))
    }

    pub fn under_water(&self, point: Vec3) -> bool {
        self.waters.iter().any(|planes| {
            planes
                .iter()
                .all(|p| p[0] * point[0] + p[1] * point[1] + p[2] * point[2] <= p[3])
        })
    }
}

fn props(map: &mut Reader, shapes: &mut Models, world: &mut Builder) -> Option<()> {
    let head = map.lump(OTHERS);
    let count = i32_at(&head, 0)?.clamp(0, 64) as usize;
    let at = (0..count)
        .map(|i| 4 + 16 * i)
        .find(|&at| i32_at(&head, at) == Some(PROPS))?;
    let (start, length) = (
        i32_at(&head, at + 8)? as usize,
        i32_at(&head, at + 12)? as usize,
    );
    let data = map.part.read(start, length)?;
    let names = i32_at(&data, 0)?.clamp(0, 20_000) as usize;
    let leaves = i32_at(&data, 4 + 128 * names)?.max(0) as usize;
    let mut at = 8 + 128 * names + 2 * leaves;
    let count = i32_at(&data, at)?.max(0) as usize;
    at += 4;
    let size = data.len().checked_sub(at)?.checked_div(count)?;
    for _ in 0..count {
        if *data.get(at + 30)? == SOLID_PROP {
            let stand = Stand::new(vec3(&data, at)?, vec3(&data, at + 12)?);
            let name = text(&data, 4 + 128 * usize::from(u16_at(&data, at + 24)?)).to_string();
            for piece in shapes.get(&name).iter() {
                let piece = stand.piece(piece);
                let sides = piece.planes.iter().map(|&plane| (plane, piece.matter, 0.0));
                world.piece(sides, &piece.corners, NO_PLANE);
            }
        }
        at += size;
    }
    Some(())
}

// What each use of a texture is made of.
fn textures(map: &mut Reader, files: &Files) -> Vec<u8> {
    let (uses, data) = (map.lump(TEXTURE_USES), map.lump(TEXTURES));
    let (names, list) = (map.lump(NAMES), map.lump(NAME_LIST));
    let kinds: Vec<u8> = (0..data.len() / 32)
        .map(|i| {
            let name = i32_at(&data, i * 32 + 12)
                .and_then(|name| i32_at(&list, name as usize * 4))
                .map(|at| plain_name(text(&names, at as usize)))
                .unwrap_or_default();
            matter::guess(surface_word(files, &name).as_deref(), &name)
        })
        .collect();
    (0..uses.len() / 72)
        .map(|i| {
            let texture = i32_at(&uses, i * 72 + 68).unwrap_or(-1);
            kinds
                .get(texture as usize)
                .copied()
                .unwrap_or(matter::CONCRETE)
        })
        .collect()
}

// Ground and rock that were pulled out of flat faces.
fn ground(map: &mut Reader, matters: &[u8], world: &mut Builder) {
    let list = map.lump(DISPLACED);
    if list.is_empty() {
        return;
    }
    let (faces, edges, edge_list) = (map.lump(FACES), map.lump(EDGES), map.lump(EDGE_LIST));
    let (corners, moved) = (map.lump(CORNERS), map.lump(DISPLACED_CORNERS));
    for at in (0..list.len() / 176).map(|i| i * 176) {
        let mut one = || -> Option<()> {
            let start = vec3(&list, at)?;
            let first = i32_at(&list, at + 12)? as usize;
            let power = i32_at(&list, at + 20)?;
            let face = usize::from(u16_at(&list, at + 36)?) * 56;
            let (edge, count) = (
                i32_at(&faces, face + 4)? as usize,
                u16_at(&faces, face + 8)?,
            );
            if count != 4 || !(2..=4).contains(&power) {
                return None;
            }
            let mut frame = [[0.0; 3]; 4];
            for (k, corner) in frame.iter_mut().enumerate() {
                let edge = i32_at(&edge_list, (edge + k) * 4)?;
                let end = usize::from(edge < 0) * 2;
                let index = u16_at(&edges, edge.unsigned_abs() as usize * 4 + end)?;
                *corner = vec3(&corners, usize::from(index) * 12)?;
            }
            let far = |corner: &Vec3| (0..3).map(|i| (corner[i] - start[i]).powi(2)).sum::<f32>();
            let near = (0..4).min_by(|&a, &b| far(&frame[a]).total_cmp(&far(&frame[b])))?;
            frame.rotate_left(near);
            let across = (1usize << power) + 1;
            let mut points = Vec::with_capacity(across * across);
            for row in 0..across {
                for column in 0..across {
                    let [s, t] = [row, column].map(|x| x as f32 / (across - 1) as f32);
                    let at = (first + row * across + column) * 20;
                    let (direction, length) = (vec3(&moved, at)?, f32_at(&moved, at + 12)?);
                    points.push(std::array::from_fn(|i| {
                        let left = frame[0][i] + (frame[1][i] - frame[0][i]) * s;
                        let right = frame[3][i] + (frame[2][i] - frame[3][i]) * s;
                        left + (right - left) * t + direction[i] * length
                    }));
                }
            }
            let texture = usize::from(u16_at(&faces, face + 10)?);
            let matter = matters.get(texture).copied().unwrap_or(matter::CONCRETE);
            // Sound does not notice detail finer than a step.
            let skip = if power == 4 { 2 } else { 1 };
            for row in (0..across - 1).step_by(skip) {
                for column in (0..across - 1).step_by(skip) {
                    let at =
                        |r: usize, c: usize| points[(row + r * skip) * across + column + c * skip];
                    let (a, b, c, d) = (at(0, 0), at(1, 0), at(1, 1), at(0, 1));
                    let pairs = if (row / skip + column / skip) % 2 == 0 {
                        [[a, b, c], [a, c, d]]
                    } else {
                        [[a, b, d], [b, c, d]]
                    };
                    pairs
                        .iter()
                        .for_each(|&triangle| world.triangle(triangle, matter));
                }
            }
            Some(())
        };
        let _ = one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_what_the_map_added() {
        for (name, plain) in [
            (
                "maps/infra_c2_m1_reserve1/concrete/old_005_0_864_-3328",
                "concrete/old_005",
            ),
            ("Maps\\a\\b/c_1", "maps/a/b/c_1"),
            ("concrete/old_1_2_3", "concrete/old_1_2_3"),
        ] {
            assert_eq!(plain_name(name), plain);
        }
    }

    fn cube(size: f32) -> Vec<[f32; 4]> {
        let mut planes = Vec::new();
        for i in 0..3 {
            for sign in [-1.0, 1.0] {
                let mut plane = [0.0, 0.0, 0.0, size];
                plane[i] = sign;
                planes.push(plane);
            }
        }
        planes
    }

    #[test]
    fn a_cube_has_square_faces() {
        let planes = cube(10.0);
        for side in 0..6 {
            let face = outline(&planes, side);
            assert_eq!(face.len(), 4);
            assert!((area(&face) - 400.0).abs() < 0.5);
        }
    }

    #[test]
    fn a_thing_is_put_where_it_stands() {
        let stand = Stand::new([100.0, 0.0, 5.0], [0.0, 90.0, 0.0]);
        let there = stand.place([10.0, 0.0, 0.0]);
        assert!((there[0] - 100.0).abs() < 1e-3 && (there[1] - 10.0).abs() < 1e-3);
        let back = stand.back(stand.out([1.0, 2.0, 3.0]));
        assert!((back[0] - 1.0).abs() < 1e-5 && (back[2] - 3.0).abs() < 1e-5);
        let piece = stand.piece(&Piece {
            planes: cube(10.0),
            corners: vec![[10.0, 10.0, 10.0]],
            matter: 0,
        });
        // The side that faced x now faces y, ten in front of the thing.
        let plane = piece.planes[1];
        assert!((plane[1] - 1.0).abs() < 1e-5 && (plane[3] - 10.0).abs() < 1e-3);
        let up = piece.planes[5];
        assert!((up[2] - 1.0).abs() < 1e-5 && (up[3] - 15.0).abs() < 1e-3);
    }
}
