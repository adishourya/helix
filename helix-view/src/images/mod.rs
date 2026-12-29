//! Images in the terminal with the kitty graphics protocol's Unicode placeholders, which kitty
//! and Ghostty support.
//!
//! An image is uploaded to the terminal once, together with a "virtual placement" of a number of
//! columns and rows. It's then shown by drawing placeholder characters: `U+10EEEE` followed by
//! diacritics encoding the row and column of the image the cell shows, in a foreground color
//! encoding the image's id. Since these are ordinary characters, images scroll, clip and redraw
//! like any other text. See <https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders>.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use crate::editor::NotebookImages;
use crate::graphics::Color;

mod diacritics;
use diacritics::DIACRITICS;

/// The placeholder character.
const PLACEHOLDER: char = '\u{10EEEE}';

/// Images can't be larger than this many rows or columns, the number of diacritics.
pub const MAX_CELLS: u16 = DIACRITICS.len() as u16;

/// Cell size in pixels used when the terminal doesn't report its size in pixels.
const DEFAULT_CELL_SIZE: (u16, u16) = (10, 20);

/// The terminal's cell size in pixels (width in the high half), 0 if unknown.
static CELL_SIZE: AtomicU32 = AtomicU32::new(0);

/// Sets the terminal's cell size in pixels, as reported by the terminal.
pub fn set_cell_size(size: Option<(u16, u16)>) {
    let packed = size
        .filter(|(width, height)| *width > 0 && *height > 0)
        .map_or(0, |(width, height)| (width as u32) << 16 | height as u32);
    CELL_SIZE.store(packed, Ordering::Relaxed);
}

/// The terminal's cell size in pixels.
pub fn cell_size() -> (u16, u16) {
    match CELL_SIZE.load(Ordering::Relaxed) {
        0 => DEFAULT_CELL_SIZE,
        packed => ((packed >> 16) as u16, packed as u16),
    }
}

/// Whether images are shown, given the `notebook.images` setting: `auto` only enables them in
/// terminals known to support Unicode placeholders, and not inside tmux, which doesn't pass the
/// protocol through by default.
pub fn enabled(setting: NotebookImages) -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    match setting {
        NotebookImages::Always => true,
        NotebookImages::Never => false,
        NotebookImages::Auto => *SUPPORTED.get_or_init(|| {
            let var = |name| std::env::var(name).unwrap_or_default();
            std::env::var_os("TMUX").is_none()
                && (var("TERM_PROGRAM") == "ghostty"
                    || matches!(var("TERM").as_str(), "xterm-ghostty" | "xterm-kitty")
                    || std::env::var_os("KITTY_WINDOW_ID").is_some())
        }),
    }
}

/// The width and height in pixels of a base64 encoded PNG, read from its header.
pub fn png_size(base64: &str) -> Option<(u32, u32)> {
    // The IHDR chunk with the size ends at byte 24, which is 32 base64 chars.
    let header = decode_base64(base64.get(..32)?)?;
    if header.get(..8)? != b"\x89PNG\r\n\x1a\n" || header.get(12..16)? != b"IHDR" {
        return None;
    }
    let number = |at: usize| Some(u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?));
    Some((number(16)?, number(20)?))
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    for chunk in input.as_bytes().chunks(4) {
        let mut bits = 0u32;
        let mut count = 0;
        for &c in chunk.iter().take_while(|&&c| c != b'=') {
            bits = bits << 6 | value(c)? as u32;
            count += 1;
        }
        bits <<= 6 * (4 - count);
        let bytes = bits.to_be_bytes();
        out.extend_from_slice(&bytes[1..count.max(1)]);
    }
    Some(out)
}

/// Standard base64 with padding, as notebooks store PNGs.
pub(crate) fn encode_base64(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let bits = chunk.iter().enumerate().fold(0u32, |bits, (i, &byte)| {
            bits | (byte as u32) << (16 - 8 * i)
        });
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(bits >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The number of columns and rows to show an image of `size` pixels in: its natural size,
/// shrunk to fit into `max` cells keeping the aspect ratio.
pub fn fit(size: (u32, u32), cell: (u16, u16), max: (u16, u16)) -> (u16, u16) {
    let (width, height) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let (cell_width, cell_height) = (cell.0.max(1) as f64, cell.1.max(1) as f64);
    let max_cols = max.0.clamp(1, MAX_CELLS) as f64;
    let max_rows = max.1.clamp(1, MAX_CELLS) as f64;
    let scale = (max_cols * cell_width / width)
        .min(max_rows * cell_height / height)
        .min(1.0);
    let cols = (width * scale / cell_width).ceil().clamp(1.0, max_cols);
    let rows = (height * scale / cell_height).ceil().clamp(1.0, max_rows);
    (cols as u16, rows as u16)
}

/// The text of the placeholder cell showing `row` and `column` of an image.
pub fn placeholder(row: u16, column: u16) -> String {
    [
        PLACEHOLDER,
        DIACRITICS[row as usize],
        DIACRITICS[column as usize],
    ]
    .into_iter()
    .collect()
}

/// The foreground color of placeholders identifying image `id`.
pub fn id_color(id: u32) -> Color {
    Color::Rgb((id >> 16) as u8, (id >> 8) as u8, id as u8)
}

/// Images uploaded to the terminal, by content and size.
#[derive(Debug, Default)]
pub struct ImageRegistry {
    ids: HashMap<(u64, u16, u16), u32>,
    /// Escape sequences for uploads that still have to be written to the terminal.
    pending: Vec<u8>,
    /// Those written, for another terminal: with a server helix outlives the first.
    sent: Vec<u8>,
    keep: bool,
}

impl ImageRegistry {
    /// The id to draw a base64 encoded PNG with in `cols` × `rows` cells, uploading it first if
    /// it's new.
    pub fn id(&mut self, png_base64: &str, cols: u16, rows: u16) -> u32 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        png_base64.hash(&mut hasher);
        let key = (hasher.finish(), cols, rows);
        if let Some(&id) = self.ids.get(&key) {
            return id;
        }
        // Ids must fit into a 24 bit color; 0 means no image.
        let id = self.ids.len() as u32 % 0xff_ffff + 1;
        self.ids.insert(key, id);
        self.upload(id, png_base64, cols, rows);
        id
    }

    fn upload(&mut self, id: u32, png_base64: &str, cols: u16, rows: u16) {
        let data: Vec<u8> = png_base64
            .bytes()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        // Payloads are sent in chunks of at most 4096 bytes.
        let mut chunks = data.chunks(4096).peekable();
        let mut first = true;
        while let Some(chunk) = chunks.next() {
            let more = u8::from(chunks.peek().is_some());
            self.pending.extend_from_slice(b"\x1b_G");
            if first {
                // Transmit (T) a PNG (f=100) and create a virtual placement for placeholders
                // (U=1), quietly (q=2: no responses that would arrive as input).
                self.pending.extend_from_slice(
                    format!("a=T,U=1,f=100,q=2,i={id},c={cols},r={rows},").as_bytes(),
                );
                first = false;
            }
            self.pending
                .extend_from_slice(format!("m={more};").as_bytes());
            self.pending.extend_from_slice(chunk);
            self.pending.extend_from_slice(b"\x1b\\");
        }
    }

    /// Whether no image was uploaded.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Escape sequences to write to the terminal before drawing the next frame.
    pub fn take_pending(&mut self) -> Vec<u8> {
        let pending = std::mem::take(&mut self.pending);
        if self.keep {
            self.sent.extend_from_slice(&pending);
        }
        pending
    }

    /// Keeps what is uploaded, for `send_again`.
    pub fn keep(&mut self) {
        self.keep = true;
    }

    /// Uploads every image once more: the terminal is another one.
    pub fn send_again(&mut self) {
        let mut all = std::mem::take(&mut self.sent);
        all.append(&mut self.pending);
        self.pending = all;
    }

    /// Escape sequence deleting all images from the terminal, e.g. when exiting.
    pub fn delete_all() -> &'static [u8] {
        b"\x1b_Ga=d,d=A,q=2\x1b\\"
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// A 2×3 pixel PNG.
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAADCAYAAAC56t6BAAAAEUlEQVR4nGP8z8Dwn4EBCwAAKAQB/VIqZQAAAABJRU5ErkJggg==";

    #[test]
    fn reads_png_size() {
        assert_eq!(Some((2, 3)), png_size(PNG));
        assert_eq!(
            None,
            png_size("aGVsbG8gd29ybGQgdGhpcyBpcyBub3QgYSBwbmcgYXQgYWxs")
        );
        assert_eq!(None, png_size("short"));
    }

    #[test]
    fn decodes_base64() {
        assert_eq!(Some(b"hello".to_vec()), decode_base64("aGVsbG8="));
        assert_eq!(Some(b"hi!".to_vec()), decode_base64("aGkh"));
        assert_eq!(None, decode_base64("a?=="));
    }

    #[test]
    fn encodes_base64() {
        assert_eq!("", encode_base64(b""));
        assert_eq!("aGVsbG8=", encode_base64(b"hello"));
        assert_eq!("aGkh", encode_base64(b"hi!"));
        assert_eq!("aA==", encode_base64(b"h"));
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(Some(bytes.clone()), decode_base64(&encode_base64(&bytes)));
    }

    #[test]
    fn fits_images() {
        // Natural size: 64×48 px in 10×20 px cells.
        assert_eq!((7, 3), fit((64, 48), (10, 20), (80, 20)));
        // A 640×480 plot shrunk to 20 rows keeps its aspect ratio.
        assert_eq!((54, 20), fit((640, 480), (10, 20), (80, 20)));
        // ...or to a narrow view.
        assert_eq!((30, 12), fit((640, 480), (10, 20), (30, 20)));
        assert_eq!((1, 1), fit((1, 1), (10, 20), (80, 20)));
        assert_eq!((MAX_CELLS, 1), fit((100_000, 10), (1, 20), (u16::MAX, 20)));
    }

    #[test]
    fn placeholders() {
        let cell = placeholder(0, 2);
        assert_eq!(
            vec!['\u{10EEEE}', '\u{0305}', '\u{030E}'],
            cell.chars().collect::<Vec<_>>()
        );
        // One grapheme, one column wide.
        use helix_core::unicode::segmentation::UnicodeSegmentation;
        assert_eq!(1, cell.graphemes(true).count());
        assert_eq!(
            1,
            helix_core::unicode::width::UnicodeWidthStr::width(cell.as_str())
        );
        assert_eq!(Color::Rgb(0x01, 0x02, 0x03), id_color(0x010203));
    }

    #[test]
    fn uploads_once_per_size() {
        let mut registry = ImageRegistry::default();
        let id = registry.id(PNG, 2, 1);
        assert_eq!(id, registry.id(PNG, 2, 1));
        let pending = String::from_utf8(registry.take_pending()).unwrap();
        assert_eq!(
            format!("\x1b_Ga=T,U=1,f=100,q=2,i={id},c=2,r=1,m=0;{PNG}\x1b\\"),
            pending
        );
        assert!(registry.take_pending().is_empty());
        assert_ne!(id, registry.id(PNG, 4, 2));
    }

    #[test]
    fn large_uploads_are_chunked() {
        let mut registry = ImageRegistry::default();
        let data = "A".repeat(5000);
        let id = registry.id(&data, 1, 1);
        let pending = String::from_utf8(registry.take_pending()).unwrap();
        let expected = format!(
            "\x1b_Ga=T,U=1,f=100,q=2,i={id},c=1,r=1,m=1;{}\x1b\\\x1b_Gm=0;{}\x1b\\",
            "A".repeat(4096),
            "A".repeat(904)
        );
        assert_eq!(expected, pending);
    }
}
