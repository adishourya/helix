//! Renders `text/latex` outputs (`display(Math(...))`, sympy results) to PNGs, shown like
//! image outputs.
//!
//! The LaTeX is converted and typeset by the `typst` CLI with the mitex package, in a
//! background thread that runs one `typst` at a time, so rendering never blocks the editor or
//! loads the machine. Until a formula is rendered, or if it can't be (no `typst`, no network
//! for the first download of the package, unsupported LaTeX), the output's text fallback is
//! shown. Rendered PNGs are kept in memory and in Helix's cache directory, keyed by the LaTeX,
//! color and resolution, so reopening a notebook doesn't run `typst` again.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::graphics::Color;

/// The typst package converting LaTeX to typst math.
const MITEX: &str = "@preview/mitex:0.2.7";

/// Bumped when [`source`] changes how formulas look, so cached renders aren't reused.
const RENDER_VERSION: u8 = 4;

/// Font size formulas are typeset at; the resolution scales them to the terminal's font.
const FONT_PT: f64 = 11.0;

/// Text color used when the theme's isn't known: light, as most themes are dark.
const DEFAULT_FOREGROUND: (u8, u8, u8) = (0xd0, 0xd0, 0xd0);

/// How formulas look: their color, resolution and the terminal's cell size in pixels, which
/// images are padded to a whole number of so the terminal doesn't scale them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LatexStyle {
    pub fg: (u8, u8, u8),
    pub ppi: u16,
    pub cell: (u16, u16),
}

impl LatexStyle {
    /// The style for the theme's text color (see [`set_foreground`]) and a terminal with cells
    /// of `cell` pixels: formulas are scaled so their text is about the size of the terminal's,
    /// times `scale` (the `latex-scale` setting).
    pub fn new(cell: (u16, u16), scale: f32) -> Self {
        // A terminal font is about 1/1.25 of the cell height. Fonts and line heights differ,
        // which `scale` corrects.
        let scale = if scale.is_finite() && scale > 0.0 {
            f64::from(scale)
        } else {
            1.0
        };
        let ppi = f64::from(cell.1.max(1)) * 72.0 / (FONT_PT * 1.25) * scale;
        Self {
            fg: foreground(),
            ppi: ppi.round().clamp(30.0, 1200.0) as u16,
            cell: (cell.0.max(1), cell.1.max(1)),
        }
    }
}

/// The theme's text color, packed with a flag in the high byte saying it's set.
static FOREGROUND: AtomicU32 = AtomicU32::new(0);

/// Sets the color formulas are drawn in from the theme's text color: called when drawing, so
/// formulas follow theme changes. Colors that aren't RGB are approximated.
pub fn set_foreground(fg: Option<Color>, bg: Option<Color>) {
    let (r, g, b) = fg
        .and_then(rgb)
        .or_else(|| {
            // Unknown text color: pick one that contrasts with the background.
            let (r, g, b) = bg.and_then(rgb)?;
            let luma = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
            Some(if luma > 128.0 {
                (0x20, 0x20, 0x20)
            } else {
                DEFAULT_FOREGROUND
            })
        })
        .unwrap_or(DEFAULT_FOREGROUND);
    let packed = 1 << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
    FOREGROUND.store(packed, Ordering::Relaxed);
}

fn foreground() -> (u8, u8, u8) {
    match FOREGROUND.load(Ordering::Relaxed) {
        0 => DEFAULT_FOREGROUND,
        packed => ((packed >> 16) as u8, (packed >> 8) as u8, packed as u8),
    }
}

/// An RGB value for a theme color, approximating the named terminal colors.
fn rgb(color: Color) -> Option<(u8, u8, u8)> {
    Some(match color {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Black => (0x00, 0x00, 0x00),
        Color::Red => (0xcd, 0x31, 0x31),
        Color::Green => (0x0d, 0xbc, 0x79),
        Color::Yellow => (0xe5, 0xe5, 0x10),
        Color::Blue => (0x24, 0x72, 0xc8),
        Color::Magenta => (0xbc, 0x3f, 0xbc),
        Color::Cyan => (0x11, 0xa8, 0xcd),
        Color::Gray => (0x80, 0x80, 0x80),
        Color::LightRed => (0xf1, 0x4c, 0x4c),
        Color::LightGreen => (0x23, 0xd1, 0x8b),
        Color::LightYellow => (0xf5, 0xf5, 0x43),
        Color::LightBlue => (0x3b, 0x8e, 0xea),
        Color::LightMagenta => (0xd6, 0x70, 0xd6),
        Color::LightCyan => (0x29, 0xb8, 0xdb),
        Color::LightGray => (0xc0, 0xc0, 0xc0),
        Color::White => (0xff, 0xff, 0xff),
        Color::Reset | Color::Indexed(_) => return None,
    })
}

/// Bumped whenever renders finish. It's part of the layout options, so that layouts cached
/// with the text fallback are redone with the new images.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Set when `typst` can't be run, to stop queueing renders.
static UNAVAILABLE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone)]
enum State {
    Pending,
    Done(Arc<str>),
    Failed,
}

struct Job {
    key: u64,
    tex: String,
    style: LatexStyle,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<u64, State>,
    queue: Option<Sender<Job>>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The base64 encoded PNG of `tex` rendered in `style`, or `None` while it's being rendered or
/// if it can't be. Starts rendering it in the background on first use.
pub fn lookup(tex: &str, style: LatexStyle) -> Option<Arc<str>> {
    if UNAVAILABLE.load(Ordering::Relaxed) {
        return None;
    }
    let key = key(tex, style);
    let mut cache = cache().lock().unwrap();
    match cache.entries.get(&key) {
        Some(State::Done(png)) => return Some(png.clone()),
        Some(State::Pending | State::Failed) => return None,
        None => {}
    }
    cache.entries.insert(key, State::Pending);
    let queue = cache.queue.get_or_insert_with(|| {
        let (sender, receiver) = channel();
        let spawned = std::thread::Builder::new()
            .name("helix-latex".into())
            .spawn(move || worker(receiver));
        if let Err(err) = spawned {
            log::warn!("Failed to start the LaTeX renderer: {err}");
        }
        sender
    });
    let job = Job {
        key,
        tex: tex.to_string(),
        style,
    };
    if queue.send(job).is_err() {
        cache.entries.insert(key, State::Failed);
    }
    None
}

/// Stores a rendered PNG, as the renderer does: for tests.
#[cfg(test)]
pub(crate) fn insert(tex: &str, style: LatexStyle, png_base64: &str) {
    let mut cache = cache().lock().unwrap();
    cache
        .entries
        .insert(key(tex, style), State::Done(png_base64.into()));
}

/// Renders queued formulas one at a time, publishing results at most every 100ms while more
/// are queued.
fn worker(receiver: Receiver<Job>) {
    let dir = std::env::temp_dir().join(format!("helix-latex-{}", std::process::id()));
    let mut published = Instant::now();
    while let Ok(job) = receiver.recv() {
        let state = match render_cached(&job, &dir) {
            Ok(png) => State::Done(png.into()),
            Err(err) => {
                log::warn!("Failed to render LaTeX {:?}: {err}", job.tex);
                State::Failed
            }
        };
        cache().lock().unwrap().entries.insert(job.key, state);
        if !more_pending() || published.elapsed() >= Duration::from_millis(100) {
            GENERATION.fetch_add(1, Ordering::Relaxed);
            helix_event::request_redraw();
            published = Instant::now();
        }
        if UNAVAILABLE.load(Ordering::Relaxed) {
            // Mark everything still queued as failed and stop.
            let mut cache = cache().lock().unwrap();
            for job in receiver.try_iter() {
                cache.entries.insert(job.key, State::Failed);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whether renders are still queued: `mpsc` can't peek, but queued renders are pending.
fn more_pending() -> bool {
    let cache = cache().lock().unwrap();
    cache
        .entries
        .values()
        .any(|state| matches!(state, State::Pending))
}

/// The disk cache file of a render.
fn cache_file(key: u64) -> PathBuf {
    helix_loader::cache_dir()
        .join("latex")
        .join(format!("{key:016x}.png"))
}

fn render_cached(job: &Job, dir: &Path) -> anyhow::Result<String> {
    let file = cache_file(job.key);
    if let Ok(png) = std::fs::read(&file) {
        return Ok(crate::images::encode_base64(&png));
    }
    let png = render(&job.tex, job.style, dir)?;
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&file, &png);
    Ok(crate::images::encode_base64(&png))
}

/// The typst document rendering `sys.inputs.tex`, as math or as text with math in it.
fn source(fg: (u8, u8, u8)) -> String {
    let (r, g, b) = fg;
    format!(
        r#"#import "{MITEX}": mitex, mitext
#set text(fill: rgb({r}, {g}, {b}), size: {FONT_PT}pt, top-edge: "bounds", bottom-edge: "bounds")
// Inline formulas in display style, as tall as formulas on their own. The label stops the rule
// from matching its own output.
#show math.equation.where(block: false): it => if it.at("label", default: none) == <display> {{ it }} else [#math.equation(block: false, math.display(it.body))<display>]
#let body = if sys.inputs.mode == "math" {{ mitex(sys.inputs.tex) }} else {{ mitext(sys.inputs.tex) }}
// The page is a whole number of terminal cells (less half a pixel, so rounding can't add a
// cell), so the terminal shows the image at its size rather than scaling it to fill the cells.
#context {{
  let pixel = 72pt / float(sys.inputs.ppi)
  let cell-width = float(sys.inputs.cell-width) * pixel
  let cell-height = float(sys.inputs.cell-height) * pixel
  let size = measure(body)
  let cells(length, cell) = calc.ceil((length + 2pt) / cell) * cell - pixel / 2
  page(
    width: cells(size.width, cell-width),
    height: cells(size.height, cell-height),
    margin: 0pt,
    fill: none,
    align(left + horizon, pad(x: 1pt, body)),
  )
}}
"#
    )
}

/// Renders `tex` to PNG bytes with `typst`.
fn render(tex: &str, style: LatexStyle, dir: &Path) -> anyhow::Result<Vec<u8>> {
    std::fs::create_dir_all(dir)?;
    let (r, g, b) = style.fg;
    let main = dir.join(format!("math-{r:02x}{g:02x}{b:02x}.typ"));
    if !main.exists() {
        std::fs::File::create(&main)?.write_all(source(style.fg).as_bytes())?;
    }
    let (mode, tex) = match strip_math(tex) {
        Some(math) => ("math", math),
        None => ("text", tex.trim()),
    };
    let output = Command::new("typst")
        .arg("compile")
        .arg("--input")
        .arg(format!("mode={mode}"))
        .arg("--input")
        .arg(format!("tex={tex}"))
        .arg("--input")
        .arg(format!("ppi={}", style.ppi))
        .arg("--input")
        .arg(format!("cell-width={}", style.cell.0))
        .arg("--input")
        .arg(format!("cell-height={}", style.cell.1))
        .arg("--format=png")
        .arg(format!("--ppi={}", style.ppi))
        .arg(&main)
        .arg("-")
        .stdin(Stdio::null())
        .output()
        .inspect_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                log::warn!("`typst` wasn't found: LaTeX outputs are shown as text");
                UNAVAILABLE.store(true, Ordering::Relaxed);
            }
        })?;
    if !output.status.success() || !output.stdout.starts_with(b"\x89PNG") {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("{}", stderr.lines().next().unwrap_or("typst failed"));
    }
    Ok(output.stdout)
}

/// The math of LaTeX that is a single formula, without its delimiters (`$`, `$$`, `\[`, `\(`),
/// or `None` if it isn't one, such as text with formulas in it.
fn strip_math(tex: &str) -> Option<&str> {
    let tex = tex.trim();
    let inner = [("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$")]
        .into_iter()
        .find_map(|(open, close)| {
            let inner = tex.strip_prefix(open)?.strip_suffix(close)?;
            Some(inner).filter(|inner| !inner.is_empty())
        })?;
    // `$a$ and $b$` starts and ends with `$` but is text.
    if inner.contains('$') || inner.contains("\\[") || inner.contains("\\(") {
        return None;
    }
    Some(inner.trim())
}

/// A stable hash (FNV-1a) of everything a render depends on, also used for the disk cache.
fn key(tex: &str, style: LatexStyle) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let (r, g, b) = style.fg;
    let (cell_width, cell_height) = style.cell;
    let parts: [&[u8]; 7] = [
        MITEX.as_bytes(),
        &[RENDER_VERSION],
        tex.as_bytes(),
        &[r, g, b],
        &style.ppi.to_le_bytes(),
        &cell_width.to_le_bytes(),
        &cell_height.to_le_bytes(),
    ];
    for part in parts {
        for &byte in part.iter().chain(&[0xff]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn strips_math_delimiters() {
        assert_eq!(strip_math("$x^2$"), Some("x^2"));
        assert_eq!(strip_math(" $$ \\frac{1}{2} $$\n"), Some("\\frac{1}{2}"));
        assert_eq!(strip_math("\\[a\\]"), Some("a"));
        assert_eq!(strip_math("\\(a\\)"), Some("a"));
        assert_eq!(
            strip_math("$\\displaystyle x^{2}$"),
            Some("\\displaystyle x^{2}")
        );
        assert_eq!(strip_math("$a$ and $b$"), None);
        assert_eq!(strip_math("The value $x$"), None);
        assert_eq!(strip_math("$$"), None);
        assert_eq!(strip_math("\\begin{align}a\\end{align}"), None);
    }

    #[test]
    fn keys_depend_on_everything() {
        let style = LatexStyle {
            fg: (1, 2, 3),
            ppi: 100,
            cell: (10, 20),
        };
        let base = key("x", style);
        assert_eq!(base, key("x", style));
        assert_ne!(base, key("y", style));
        assert_ne!(base, key("x", LatexStyle { ppi: 101, ..style }));
        assert_ne!(
            base,
            key(
                "x",
                LatexStyle {
                    cell: (10, 21),
                    ..style
                }
            )
        );
        assert_ne!(
            base,
            key(
                "x",
                LatexStyle {
                    fg: (1, 2, 4),
                    ..style
                }
            )
        );
    }

    #[test]
    fn source_sets_color() {
        let source = source((1, 2, 3));
        assert!(source.contains(MITEX));
        assert!(source.contains("rgb(1, 2, 3)"));
    }

    /// Renders with the real `typst`, which downloads mitex on first use: only run when
    /// `HELIX_TEST_TYPST` is set.
    #[test]
    fn renders_with_typst() {
        if std::env::var_os("HELIX_TEST_TYPST").is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("helix-latex-test-{}", std::process::id()));
        let style = LatexStyle {
            fg: (200, 100, 50),
            ppi: 150,
            cell: (11, 23),
        };
        for tex in [
            "$\\displaystyle \\frac{\\sqrt{\\pi}}{2}$",
            "The value is $\\alpha = 1$",
            "$$\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}$$",
        ] {
            let png = render(tex, style, &dir).unwrap();
            let size = crate::images::png_size(&crate::images::encode_base64(&png)).unwrap();
            assert!(size.0 > 10 && size.1 > 10, "{tex}: {size:?}");
            // A whole number of cells, so the terminal doesn't scale it: exactly that many
            // cells in `images::fit`.
            let (cols, rows) = crate::images::fit(size, style.cell, (200, 50));
            assert!(
                u32::from(cols * style.cell.0) - size.0 <= 1,
                "{tex}: {size:?}"
            );
            assert!(
                u32::from(rows * style.cell.1) - size.1 <= 1,
                "{tex}: {size:?}"
            );
        }
        // Text lines grow to fit tall inline formulas rather than clipping them.
        let line = render("The value is $x$", style, &dir).unwrap();
        let fraction = render("The value is $\\frac{a^2}{b_2}$", style, &dir).unwrap();
        let height = |png: &[u8]| {
            crate::images::png_size(&crate::images::encode_base64(png))
                .unwrap()
                .1
        };
        assert!(height(&fraction) > height(&line) * 3 / 2);
        assert!(render("$\\frac{$", style, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
