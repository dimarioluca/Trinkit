use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

const DARK: [u8; 3] = [0x1B, 0x1D, 0x24];
const LIGHT: [u8; 3] = [0xC5, 0xCC, 0xB8];
const GREEN: [u8; 3] = [0x7C, 0xC2, 0x5A];
const BLUE: [u8; 3] = [0x5B, 0xA4, 0xE0];

const BADGE: [&str; 13] = [
    "....#####....",
    "..#########..",
    ".###########.",
    ".###########.",
    "#############",
    "#############",
    "#############",
    "#############",
    "#############",
    ".###########.",
    ".###########.",
    "..#########..",
    "....#####....",
];

const DPAD: [&str; 13] = [
    "....#####....",
    "....#####....",
    "....#####....",
    "....#####....",
    "#############",
    "##o#######o##",
    "#oo#######oo#",
    "##o#######o##",
    "#############",
    "....#####....",
    "....#####....",
    "....#####....",
    "....#####....",
];

const LETTER_A: [&str; 7] = [
    "..ooo..", ".oo.oo.", ".oo.oo.", ".ooooo.", ".oo.oo.", ".oo.oo.", ".oo.oo.",
];

const LETTER_X: [&str; 7] = [
    ".oo.oo.", ".oo.oo.", "..ooo..", "..ooo..", "..ooo..", ".oo.oo.", ".oo.oo.",
];

const OVERLAPPING_WINDOWS: [&str; 7] = [
    "ooooo..", "o...o..", "o.ooooo", "o.o...o", "ooo...o", "..o...o", "..ooooo",
];

const THREE_LINES: [&str; 7] = [
    ".......", "ooooooo", ".......", "ooooooo", ".......", "ooooooo", ".......",
];

pub fn dpad() -> Image {
    Image::from_rgba8(draw(&DPAD, &[], LIGHT))
}

pub fn button_a() -> Image {
    Image::from_rgba8(draw(&BADGE, &LETTER_A, GREEN))
}

pub fn button_x() -> Image {
    Image::from_rgba8(draw(&BADGE, &LETTER_X, BLUE))
}

pub fn button_view() -> Image {
    Image::from_rgba8(draw(&BADGE, &OVERLAPPING_WINDOWS, LIGHT))
}

pub fn button_options() -> Image {
    Image::from_rgba8(draw(&BADGE, &THREE_LINES, LIGHT))
}

fn draw(shape: &[&str], symbol: &[&str], color: [u8; 3]) -> SharedPixelBuffer<Rgba8Pixel> {
    let width = shape.first().map_or(0, |row| row.len());
    let mut icon = SharedPixelBuffer::new(width as u32, shape.len() as u32);
    stamp(&mut icon, shape, 0, color);
    stamp(&mut icon, symbol, (shape.len() - symbol.len()) / 2, color);
    icon
}

fn stamp(
    icon: &mut SharedPixelBuffer<Rgba8Pixel>,
    rows: &[&str],
    offset: usize,
    color: [u8; 3],
) {
    let width = icon.width() as usize;
    let pixels = icon.make_mut_slice();
    for (y, row) in rows.iter().enumerate() {
        for (x, cell) in row.bytes().enumerate() {
            let [r, g, b] = match cell {
                b'#' => color,
                b'o' => DARK,
                _ => continue,
            };
            pixels[(y + offset) * width + x + offset] = Rgba8Pixel::new(r, g, b, 0xFF);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_have_regular_sizes() {
        for shape in [BADGE, DPAD] {
            assert!(shape.iter().all(|row| row.len() == shape.len()));
        }
        for symbol in [LETTER_A, LETTER_X, OVERLAPPING_WINDOWS, THREE_LINES] {
            assert!(symbol.iter().all(|row| row.len() == symbol.len()));
        }
    }

    #[test]
    fn symbols_are_centered_on_the_badge() {
        let icon = draw(&BADGE, &THREE_LINES, LIGHT);
        let pixel = |x: usize, y: usize| icon.as_slice()[y * 13 + x];

        assert_eq!(pixel(0, 0).a, 0);
        assert_eq!(pixel(6, 3), Rgba8Pixel::new(LIGHT[0], LIGHT[1], LIGHT[2], 0xFF));
        assert_eq!(pixel(3, 4), Rgba8Pixel::new(DARK[0], DARK[1], DARK[2], 0xFF));
        assert_eq!(pixel(9, 8), Rgba8Pixel::new(DARK[0], DARK[1], DARK[2], 0xFF));
    }
}
