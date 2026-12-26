//! The solid shape of a model, from the file its physics are made with. It is a
//! set of convex pieces in the format of the Ipion engine.

use super::files::{f32_at, i32_at, u16_at};
use super::matter;

pub(crate) type Vec3 = [f32; 3];

// Metres, with another axis up, to the game's inches.
const INCHES: f32 = 39.370_08;
const NODE: usize = 28;
const TRIANGLE: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    // Each plane has its normal, and how far along it lies.
    pub planes: Vec<[f32; 4]>,
    pub corners: Vec<Vec3>,
    pub matter: u8,
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn less(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

// The planes around a cloud of corners, given its triangles.
fn planes(corners: &[Vec3], triangles: &[[usize; 3]]) -> Vec<[f32; 4]> {
    let count = corners.len().max(1) as f32;
    let middle: Vec3 =
        std::array::from_fn(|i| corners.iter().map(|corner| corner[i]).sum::<f32>() / count);
    let mut planes: Vec<[f32; 4]> = Vec::new();
    for triangle in triangles {
        let [a, b, c] = triangle.map(|i| corners[i]);
        let normal = cross(less(b, a), less(c, a));
        let length = dot(normal, normal).sqrt();
        if length < 1e-3 {
            continue;
        }
        let mut normal = normal.map(|x| x / length);
        let mut distance = dot(normal, a);
        if dot(normal, middle) > distance {
            normal = normal.map(|x| -x);
            distance = -distance;
        }
        let same = |plane: &[f32; 4]| {
            dot([plane[0], plane[1], plane[2]], normal) > 0.9995
                && (plane[3] - distance).abs() < 0.3
        };
        if !planes.iter().any(same) {
            planes.push([normal[0], normal[1], normal[2], distance]);
        }
    }
    planes
}

fn piece(data: &[u8], ledge: usize) -> Option<Piece> {
    let points = ledge.checked_add_signed(i32_at(data, ledge)? as isize)?;
    let count = usize::from(u16_at(data, ledge + 12)?);
    let mut numbers: Vec<usize> = Vec::new();
    let mut corners = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..count {
        let at = ledge + 16 + i * TRIANGLE;
        let mut triangle = [0; 3];
        for (k, corner) in triangle.iter_mut().enumerate() {
            let number = usize::from(u16_at(data, at + 4 + 4 * k)?);
            *corner = match numbers.iter().position(|&known| known == number) {
                Some(known) => known,
                None => {
                    let at = points + 16 * number;
                    let [x, y, z] = [
                        f32_at(data, at)?,
                        f32_at(data, at + 4)?,
                        f32_at(data, at + 8)?,
                    ];
                    numbers.push(number);
                    corners.push([x * INCHES, z * INCHES, -y * INCHES]);
                    corners.len() - 1
                }
            };
        }
        triangles.push(triangle);
    }
    let planes = planes(&corners, &triangles);
    // Fewer than these do not enclose anything.
    (planes.len() >= 4).then_some(Piece {
        planes,
        corners,
        matter: matter::CONCRETE,
    })
}

fn surface(data: &[u8], start: usize, pieces: &mut Vec<Piece>) -> Option<()> {
    let root = start.checked_add_signed(i32_at(data, start + 32)? as isize)?;
    let mut open = vec![root];
    // Bounded, in case a file leads in circles.
    for _ in 0..20_000 {
        let Some(node) = open.pop() else { break };
        let right = i32_at(data, node)?;
        if right == 0 {
            let ledge = node.checked_add_signed(i32_at(data, node + 4)? as isize)?;
            pieces.extend(piece(data, ledge));
        } else {
            open.push(node.checked_add_signed(right as isize)?);
            open.push(node + NODE);
        }
    }
    Some(())
}

// The material of each solid, from the words at the end of the file.
fn surfaces(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut words = text.split('"').skip(1).step_by(2);
    let mut index = 0;
    while let Some(word) = words.next() {
        match word {
            "index" => index = words.next().and_then(|word| word.parse().ok()).unwrap_or(0),
            "surfaceprop" => found.extend(words.next().map(|word| (index, word.to_string()))),
            _ => {}
        }
    }
    found
}

// The convex pieces of each solid of a model. A model whose parts move has
// several, each where its bone is.
pub(crate) fn read(data: &[u8], name: &str) -> Option<Vec<Vec<Piece>>> {
    let solids = i32_at(data, 8)?.clamp(0, 256) as usize;
    let mut at = i32_at(data, 0)? as usize;
    let mut found = Vec::with_capacity(solids);
    for _ in 0..solids {
        let size = i32_at(data, at)? as usize;
        let head = at + 4;
        let start = if data.get(head..head + 4)? == b"VPHY" {
            head + 28
        } else {
            head
        };
        let mut pieces = Vec::new();
        let _ = surface(data, start, &mut pieces);
        found.push(pieces);
        at = head.checked_add(size)?;
    }
    let text = String::from_utf8_lossy(data.get(at..).unwrap_or_default()).into_owned();
    let surfaces = surfaces(&text);
    for (i, pieces) in found.iter_mut().enumerate() {
        let own = surfaces.iter().find(|(index, _)| *index == i);
        let word = own.or(surfaces.first()).map(|(_, word)| word.as_str());
        let matter = matter::guess(word, name);
        pieces.iter_mut().for_each(|piece| piece.matter = matter);
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    // One tetrahedron in the format of the physics engine.
    fn file() -> Vec<u8> {
        let corners: [[f32; 3]; 4] = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let triangles = [[0u32, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]];
        let mut solid = b"VPHY".to_vec();
        solid.extend([0; 24]);
        solid.extend([0; 32]);
        // The tree starts after the head of the surface, with one leaf.
        solid.extend(48i32.to_le_bytes());
        solid.extend([0; 12]);
        solid.extend(0i32.to_le_bytes());
        solid.extend(28i32.to_le_bytes());
        solid.extend([0; 20]);
        solid.extend((16 + 4 * 16i32).to_le_bytes());
        solid.extend([0; 8]);
        solid.extend(4u16.to_le_bytes());
        solid.extend([0; 2]);
        for triangle in triangles {
            solid.extend([0; 4]);
            triangle
                .iter()
                .for_each(|corner| solid.extend(corner.to_le_bytes()));
        }
        for corner in corners {
            corner.iter().for_each(|x| solid.extend(x.to_le_bytes()));
            solid.extend([0; 4]);
        }
        let mut data = Vec::new();
        for value in [16i32, 0, 1, 0, solid.len() as i32] {
            data.extend(value.to_le_bytes());
        }
        data.extend(solid);
        data.extend(b"solid {\n\"index\" \"0\"\n\"surfaceprop\" \"wood\"\n}\n");
        data
    }

    #[test]
    fn a_model_gives_its_shape() {
        let solids = read(&file(), "models/thing.mdl").unwrap();
        assert_eq!(solids.len(), 1);
        let [piece] = &solids[0][..] else { panic!() };
        assert_eq!((piece.planes.len(), piece.corners.len()), (4, 4));
        assert_eq!(piece.matter, matter::WOOD);
        // A point inside is behind every plane, one outside is not.
        let inside = |point: Vec3| {
            piece
                .planes
                .iter()
                .all(|p| dot([p[0], p[1], p[2]], point) <= p[3] + 0.01)
        };
        assert!(inside([4.0, 4.0, -4.0]));
        assert!(!inside([4.0, 4.0, 4.0]));
        assert!(!inside([30.0, 30.0, -30.0]));
    }

    #[test]
    fn a_broken_file_is_no_shape() {
        let whole = file();
        for length in 0..whole.len() {
            let _ = read(&whole[..length], "");
        }
        let mut bent = whole.clone();
        for at in 0..bent.len() {
            bent[at] ^= 0x5A;
            let _ = read(&bent, "");
            bent[at] ^= 0x5A;
        }
    }
}
