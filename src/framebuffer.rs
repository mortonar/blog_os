//! Text console on top of the pixel framebuffer that bootloader 0.11 sets up.
//!
//! Bootloader 0.9 left the CPU in VGA text mode, so printing meant writing
//! (ASCII byte, color) pairs to the memory-mapped buffer at 0xb8000. Bootloader
//! 0.11 switches to a graphical mode instead (VESA on BIOS, GOP on UEFI) and
//! passes a linear framebuffer in `BootInfo`. There is no hardware text mode
//! any more, so this module rasterizes each character itself using the
//! `noto-sans-mono-bitmap` font.
//!
//! The behaviour mirrors the old VGA writer: text is always written to the
//! last line and the screen scrolls up on newline. Alongside the pixels we
//! keep a small grid of the bytes written per cell, so tests can check what
//! is on screen without decoding pixels.

use bootloader_api::info::{FrameBuffer, FrameBufferInfo, PixelFormat};
use core::fmt;
use noto_sans_mono_bitmap::{FontWeight, RasterHeight, get_raster, get_raster_width};
use spin::Mutex;
use x86_64::instructions::interrupts;

const FONT_WEIGHT: FontWeight = FontWeight::Regular;
const RASTER_HEIGHT: RasterHeight = RasterHeight::Size16;
const CHAR_WIDTH: usize = get_raster_width(FONT_WEIGHT, RASTER_HEIGHT);
const LINE_HEIGHT: usize = RASTER_HEIGHT.val();
/// Character used for bytes outside printable ASCII (the VGA writer used 0xfe, `■`).
const REPLACEMENT_CHAR: char = '�';

/// Upper bound on the text grid. 256x128 cells covers up to 2048x2048 pixels
/// with this font; larger screens just leave a border unused.
const MAX_COLS: usize = 256;
const MAX_ROWS: usize = 128;

/// Global console. It starts without a framebuffer, in which case printing is
/// a no-op, until [`init`] hands it the one from `BootInfo`.
pub static WRITER: Mutex<Writer> = Mutex::new(Writer::new());

/// Attach the bootloader's framebuffer to the global console and clear it.
pub fn init(framebuffer: FrameBuffer) {
    interrupts::without_interrupts(|| WRITER.lock().attach(framebuffer));
}

#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ($crate::print!("{}\n", format_args!($($arg)*)));
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => ($crate::framebuffer::_print(format_args!($($arg)*)));
}

#[doc(hidden)]
pub fn _print(args: fmt::Arguments) {
    use core::fmt::Write;
    interrupts::without_interrupts(|| {
        WRITER.lock().write_fmt(args).unwrap();
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0 };
    pub const YELLOW: Color = Color {
        r: 255,
        g: 255,
        b: 85,
    };
}

pub struct Writer {
    buffer: Option<&'static mut [u8]>,
    info: Option<FrameBufferInfo>,
    /// What was written to each cell, in the same layout as on screen.
    text: [[u8; MAX_COLS]; MAX_ROWS],
    rows: usize,
    cols: usize,
    /// Position in the last row.
    column_position: usize,
    foreground: Color,
}

impl Writer {
    const fn new() -> Self {
        Writer {
            buffer: None,
            info: None,
            text: [[b' '; MAX_COLS]; MAX_ROWS],
            rows: 0,
            cols: 0,
            column_position: 0,
            foreground: Color::YELLOW,
        }
    }

    fn attach(&mut self, framebuffer: FrameBuffer) {
        let info = framebuffer.info();
        self.cols = (info.width / CHAR_WIDTH).min(MAX_COLS);
        self.rows = (info.height / LINE_HEIGHT).min(MAX_ROWS);
        self.info = Some(info);
        self.buffer = Some(framebuffer.into_buffer());
        self.column_position = 0;
        self.clear();
    }

    /// Text grid size in characters, as `(columns, rows)`.
    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// The byte last written to the given cell.
    pub fn char_at(&self, row: usize, col: usize) -> u8 {
        self.text[row][col]
    }

    pub fn write_string(&mut self, s: &str) {
        for byte in s.bytes() {
            match byte {
                // printable ASCII byte or newline
                0x20..=0x7e | b'\n' => self.write_byte(byte),
                // not part of printable ASCII range
                _ => self.write_byte(0xfe),
            }
        }
    }

    pub fn write_byte(&mut self, byte: u8) {
        if self.buffer.is_none() {
            return;
        }
        match byte {
            b'\n' => self.new_line(),
            byte => {
                if self.column_position >= self.cols {
                    self.new_line();
                }
                let row = self.rows - 1;
                let col = self.column_position;
                self.text[row][col] = byte;
                self.draw_char(row, col, byte);
                self.column_position += 1;
            }
        }
    }

    fn new_line(&mut self) {
        // Shift the text grid up one row.
        self.text.copy_within(1..self.rows, 0);
        self.text[self.rows - 1] = [b' '; MAX_COLS];

        // Shift the pixels up one text line. Rows of pixels are `stride`
        // pixels apart in memory, so the whole text area is one contiguous
        // range and a single memmove scrolls it.
        let line_bytes = self.line_bytes();
        let text_area = line_bytes * self.rows;
        let buffer = self.buffer.as_mut().unwrap();
        buffer.copy_within(line_bytes..text_area, 0);
        buffer[text_area - line_bytes..text_area].fill(0);

        self.column_position = 0;
    }

    fn clear(&mut self) {
        self.text = [[b' '; MAX_COLS]; MAX_ROWS];
        if let Some(buffer) = self.buffer.as_mut() {
            buffer.fill(0);
        }
    }

    fn line_bytes(&self) -> usize {
        let info = self.info.as_ref().unwrap();
        LINE_HEIGHT * info.stride * info.bytes_per_pixel
    }

    fn draw_char(&mut self, row: usize, col: usize, byte: u8) {
        let c = match byte {
            0x20..=0x7e => byte as char,
            _ => REPLACEMENT_CHAR,
        };
        let raster = get_raster(c, FONT_WEIGHT, RASTER_HEIGHT)
            .or_else(|| get_raster('?', FONT_WEIGHT, RASTER_HEIGHT))
            .expect("font has no glyph for '?'");
        let x0 = col * CHAR_WIDTH;
        let y0 = row * LINE_HEIGHT;
        for (dy, line) in raster.raster().iter().enumerate() {
            for (dx, &intensity) in line.iter().enumerate() {
                self.write_pixel(x0 + dx, y0 + dy, scale(self.foreground, intensity));
            }
        }
    }

    fn write_pixel(&mut self, x: usize, y: usize, color: Color) {
        let info = self.info.as_ref().unwrap();
        let bpp = info.bytes_per_pixel;
        let offset = (y * info.stride + x) * bpp;
        let gray = ((color.r as u16 + color.g as u16 + color.b as u16) / 3) as u8;
        let bytes: [u8; 4] = match info.pixel_format {
            PixelFormat::Rgb => [color.r, color.g, color.b, 0],
            PixelFormat::Bgr => [color.b, color.g, color.r, 0],
            PixelFormat::U8 => [gray, 0, 0, 0],
            // `PixelFormat` is non-exhaustive; fall back to RGB.
            _ => [color.r, color.g, color.b, 0],
        };
        let buffer = self.buffer.as_mut().unwrap();
        let n = bpp.min(4);
        buffer[offset..offset + n].copy_from_slice(&bytes[..n]);
    }
}

/// Anti-aliased glyphs come as per-pixel intensities; blend toward black.
fn scale(color: Color, intensity: u8) -> Color {
    let f = |c: u8| ((c as u16 * intensity as u16) / 255) as u8;
    Color {
        r: f(color.r),
        g: f(color.g),
        b: f(color.b),
    }
}

impl fmt::Write for Writer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.write_string(s);
        Ok(())
    }
}

#[test_case]
fn test_println_simple() {
    println!("test_println_simple output");
}

#[test_case]
fn test_println_many() {
    for _ in 0..200 {
        println!("test_println_many output");
    }
}

#[test_case]
fn test_println_output() {
    use core::fmt::Write;
    let s = "Some test string that fits on a single line";
    interrupts::without_interrupts(|| {
        let mut writer = WRITER.lock();
        let (_, rows) = writer.size();
        assert!(rows >= 2, "framebuffer console not initialized");
        // Clear any current partial line (e.g. written by timer interrupt handler)
        writeln!(writer, "\n{}", s).expect("writeln failed");
        for (i, c) in s.chars().enumerate() {
            assert_eq!(char::from(writer.char_at(rows - 2, i)), c);
        }
    });
}

#[test_case]
fn test_println_draws_pixels() {
    use core::fmt::Write;
    interrupts::without_interrupts(|| {
        let mut writer = WRITER.lock();
        // Leave the last line empty, then check that the glyph cell of the
        // first character on the line above actually got non-black pixels.
        writeln!(writer, "\n#").expect("writeln failed");
        let info = writer.info.unwrap();
        let rows = writer.rows;
        let buffer = writer.buffer.as_ref().unwrap();
        let y0 = (rows - 2) * LINE_HEIGHT;
        let lit = (y0..y0 + LINE_HEIGHT).any(|y| {
            let start = y * info.stride * info.bytes_per_pixel;
            buffer[start..start + CHAR_WIDTH * info.bytes_per_pixel]
                .iter()
                .any(|&b| b != 0)
        });
        assert!(lit, "no pixels drawn for '#'");
    });
}
