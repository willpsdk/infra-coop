use crate::Ptr;

pub(super) const SIDE: usize = 512;
const HIGH: usize = 732;
const EDGE: f32 = 64.0;
const CARD: [f32; 3] = [239.0, 239.0, 239.0];
const SLEEVE: [f32; 3] = [188.0, 202.0, 203.0];
const INK: [f32; 3] = [28.0, 33.0, 40.0];
const PICTURE: usize = 330;
const TOP: usize = 96;
const NAME_TOP: usize = 450;
const NAME_HIGH: usize = 216;
const NAME_WIDE: usize = 416;

pub(super) struct Picture {
    pub wide: usize,
    pub high: usize,
    pub pixels: Vec<u8>,
}

type Canvas = Vec<[f32; 3]>;

fn mix(a: [f32; 3], b: [f32; 3], part: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn card() -> Canvas {
    let (wide, high) = (SIDE as f32, HIGH as f32);
    let mut canvas = Vec::with_capacity(SIDE * HIGH);
    for y in 0..HIGH {
        for x in 0..SIDE {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (EDGE - x.min(wide - x)).max(0.0);
            let dy = (EDGE - y.min(high - y)).max(0.0);
            let part = smooth((dx.hypot(dy) - 0.3 * EDGE) / (0.55 * EDGE));
            canvas.push(mix(CARD, SLEEVE, part));
        }
    }
    canvas
}

impl Picture {
    fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let range = |at: usize, count: usize| {
            let from = at * count / PICTURE;
            from..((at + 1) * count)
                .div_ceil(PICTURE)
                .clamp(from + 1, count.max(from + 1))
        };
        let (mut sum, mut count) = ([0.0; 3], 0.0);
        for row in range(y, self.high) {
            for column in range(x, self.wide) {
                let i = 4 * (row * self.wide + column);
                let Some(&[r, g, b, a]) = self.pixels.get(i..i + 4).and_then(|p| p.first_chunk())
                else {
                    continue;
                };
                let colour = [r, g, b].map(f32::from);
                let seen = mix([128.0; 3], colour, f32::from(a) / 255.0);
                (0..3).for_each(|i| sum[i] += seen[i]);
                count += 1.0;
            }
        }
        sum.map(|x| x / f32::max(count, 1.0))
    }

    fn is_whole(&self) -> bool {
        self.wide > 0 && self.high > 0 && self.pixels.len() >= 4 * self.wide * self.high
    }
}

fn nobody(x: usize, y: usize) -> [f32; 3] {
    let [x, y] = [x, y].map(|at| (at as f32 + 0.5) / PICTURE as f32);
    let head = 0.19 - (x - 0.5).hypot((y - 0.38) * 0.88);
    let body = 0.36 - (x - 0.5).hypot((y - 1.02) * 0.95);
    let part = smooth(head.max(body) * PICTURE as f32 / 2.0 + 0.5);
    mix([205.0, 210.0, 214.0], [128.0, 137.0, 145.0], part)
}

pub(super) fn badge(name: &str, picture: Option<&Picture>) -> Vec<Vec<u8>> {
    let mut canvas = card();
    let left = (SIDE - PICTURE) / 2;
    let picture = picture.filter(|picture| picture.is_whole());
    for y in 0..PICTURE {
        for x in 0..PICTURE {
            canvas[(TOP + y) * SIDE + left + x] = match picture {
                Some(picture) => picture.at(x, y),
                None => nobody(x, y),
            };
        }
    }
    let ink = write(name, NAME_WIDE, NAME_HIGH);
    let left = (SIDE - NAME_WIDE) / 2;
    for (i, ink) in ink.into_iter().enumerate() {
        let to = &mut canvas[(NAME_TOP + i / NAME_WIDE) * SIDE + left + i % NAME_WIDE];
        *to = mix(*to, INK, f32::from(ink) / 255.0);
    }
    shrink(squeeze(&canvas))
}

fn squeeze(canvas: &Canvas) -> Canvas {
    let step = HIGH as f32 / SIDE as f32;
    let mut out = Vec::with_capacity(SIDE * SIDE);
    for y in 0..SIDE {
        let (from, to) = (y as f32 * step, (y + 1) as f32 * step);
        for x in 0..SIDE {
            let mut sum = [0.0; 3];
            for row in from as usize..(to.ceil() as usize).min(HIGH) {
                let part = (to.min(row as f32 + 1.0) - from.max(row as f32)) / step;
                let seen = canvas[row * SIDE + x];
                (0..3).for_each(|i| sum[i] += seen[i] * part);
            }
            out.push(sum);
        }
    }
    out
}

fn shrink(mut canvas: Canvas) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    let mut side = SIDE;
    loop {
        let bytes = canvas.iter().flat_map(|&[r, g, b]| {
            let [b, g, r] = [b, g, r].map(|x| (x + 0.5) as u8);
            [b, g, r, 255]
        });
        all.push(bytes.collect());
        if side == 1 {
            return all;
        }
        let half = side / 2;
        let mut next = Vec::with_capacity(half * half);
        for y in 0..half {
            for x in 0..half {
                let at = 2 * (y * side + x);
                let four = [at, at + 1, at + side, at + side + 1].map(|at| canvas[at]);
                next.push(std::array::from_fn(|i| {
                    four.iter().map(|colour| colour[i]).sum::<f32>() / 4.0
                }));
            }
        }
        (canvas, side) = (next, half);
    }
}

#[repr(C)]
struct Header {
    size: u32,
    wide: i32,
    high: i32,
    planes: u16,
    bits: u16,
    rest: [u32; 7],
}

#[repr(C)]
struct Rectangle {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(other: Ptr) -> Ptr;
    fn CreateDIBSection(
        context: Ptr,
        header: *const Header,
        usage: u32,
        bits: *mut *mut u8,
        section: Ptr,
        offset: u32,
    ) -> Ptr;
    #[allow(clippy::too_many_arguments)]
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        characters: u32,
        precision: u32,
        clipping: u32,
        quality: u32,
        family: u32,
        face: *const u16,
    ) -> Ptr;
    fn SelectObject(context: Ptr, object: Ptr) -> Ptr;
    fn SetTextColor(context: Ptr, colour: u32) -> u32;
    fn SetBkMode(context: Ptr, mode: i32) -> i32;
    fn DeleteObject(object: Ptr) -> i32;
    fn DeleteDC(context: Ptr) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn DrawTextW(
        context: Ptr,
        text: *const u16,
        length: i32,
        place: *mut Rectangle,
        format: u32,
    ) -> i32;
}

const ANTIALIASED: u32 = 4;
const SEMIBOLD: i32 = 600;
const TRANSPARENT: i32 = 1;
const CENTRE: u32 = 0x1;
const WORDS: u32 = 0x10;
const MEASURE: u32 = 0x400;
const PLAIN: u32 = 0x800;
const LETTERS: u32 = 0x2000;
const DOTS: u32 = 0x8000;

fn write(text: &str, wide: usize, high: usize) -> Vec<u8> {
    let nothing = vec![0; wide * high];
    let text: Vec<u16> = text.trim().encode_utf16().take(64).collect();
    if text.is_empty() {
        return nothing;
    }
    let face: Vec<u16> = "Segoe UI Semibold\0".encode_utf16().collect();
    let header = Header {
        size: size_of::<Header>() as u32,
        wide: wide as i32,
        high: -(high as i32),
        planes: 1,
        bits: 32,
        rest: [0; 7],
    };
    let length = text.len() as i32;
    unsafe {
        let context = CreateCompatibleDC(std::ptr::null_mut());
        let mut bits = std::ptr::null_mut();
        let null = std::ptr::null_mut();
        let bitmap = CreateDIBSection(context, &raw const header, 0, &raw mut bits, null, 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(context);
            return nothing;
        }
        let old_bitmap = SelectObject(context, bitmap);
        SetTextColor(context, 0x00FF_FFFF);
        SetBkMode(context, TRANSPARENT);
        for size in [104, 92, 80, 70, 62, 54, 48] {
            let font = CreateFontW(
                -size,
                0,
                0,
                0,
                SEMIBOLD,
                0,
                0,
                0,
                1,
                0,
                0,
                ANTIALIASED,
                0,
                face.as_ptr(),
            );
            let old_font = SelectObject(context, font);
            let mut place = Rectangle {
                left: 0,
                top: 0,
                right: wide as i32,
                bottom: high as i32,
            };
            let format = CENTRE | PLAIN | WORDS;
            let needs = |place: &mut Rectangle, more| {
                DrawTextW(
                    context,
                    text.as_ptr(),
                    length,
                    place,
                    format | more | MEASURE,
                )
            };
            needs(&mut place, 0);
            let last = size == 48;
            let fits = place.right - place.left <= wide as i32 && place.bottom <= high as i32;
            if fits || last {
                let more = if fits { 0 } else { LETTERS | DOTS };
                let used = if fits { place.bottom } else { high as i32 };
                place = Rectangle {
                    left: 0,
                    top: (high as i32 - used).max(0) / 2,
                    right: wide as i32,
                    bottom: high as i32,
                };
                DrawTextW(
                    context,
                    text.as_ptr(),
                    length,
                    &raw mut place,
                    format | more,
                );
            }
            SelectObject(context, old_font);
            DeleteObject(font);
            if fits {
                break;
            }
        }
        let pixels = std::slice::from_raw_parts(bits, 4 * wide * high);
        let ink = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[1])
            .collect();
        SelectObject(context, old_bitmap);
        DeleteObject(bitmap);
        DeleteDC(context);
        ink
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_is_there() {
        let all = badge("Mark", None);
        let sizes: Vec<usize> = all.iter().map(Vec::len).collect();
        let wanted: Vec<usize> = (0..10).map(|i| 4 * (SIDE >> i) * (SIDE >> i)).collect();
        assert_eq!(sizes, wanted);
        assert!(all.iter().flatten().skip(3).step_by(4).all(|a| *a == 255));
    }

    #[test]
    fn a_picture_keeps_its_colours_and_its_sides() {
        let pixels = (0..64 * 64).flat_map(|i| {
            if i % 64 < 32 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        });
        let picture = Picture {
            wide: 64,
            high: 64,
            pixels: pixels.collect(),
        };
        let all = badge("", Some(&picture));
        let row = (TOP + PICTURE / 2) * SIDE / HIGH;
        let at = |x: usize| &all[0][4 * (row * SIDE + x)..][..4];
        assert_eq!(at(SIDE / 2 - 60), [0, 0, 255, 255]);
        assert_eq!(at(SIDE / 2 + 60), [255, 0, 0, 255]);
        let half = Picture {
            pixels: picture.pixels[..100].to_vec(),
            ..picture
        };
        assert_eq!(badge("", Some(&half)), badge("", None));
    }

    #[test]
    fn a_name_is_written_however_long_it_is() {
        let ink = |name: &str| write(name, NAME_WIDE, NAME_HIGH);
        let dark = |ink: &[u8]| ink.iter().filter(|x| **x > 128).count();
        assert_eq!(dark(&ink("  ")), 0);
        assert!(dark(&ink("willp")) > 1000);
        assert!(dark(&ink(&"W".repeat(64))) > 1000);
        let ink = ink("H");
        let columns: Vec<usize> = (0..ink.len())
            .filter(|i| ink[*i] > 128)
            .map(|i| i % NAME_WIDE)
            .collect();
        let (from, to) = (columns.iter().min().unwrap(), columns.iter().max().unwrap());
        assert!((from + to).abs_diff(NAME_WIDE) < 12);
    }
}
