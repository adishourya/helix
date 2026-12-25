//! A terminal inside helix: a program in a pseudo-terminal, drawn in a rectangle of helix's
//! screen, with keys, the mouse and pastes passed on to it. The explorer runs yazi in one.
//!
//! The terminal itself (escape sequences, the grid, answers to the program's questions about
//! the terminal) is `alacritty_terminal`'s; this draws its cells with helix's and turns helix's
//! keys and clicks into the bytes a terminal sends.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color as TermColor, NamedColor, Rgb};
use helix_view::graphics::{Color, CursorKind, Modifier, Rect, Style};
use helix_view::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use tui::buffer::Buffer as Surface;

/// A cell's size in pixels, for programs that ask (none of them draw pictures here).
const CELL: (u16, u16) = (8, 16);

/// The terminal's size in cells.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Size {
    columns: u16,
    lines: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines as usize
    }

    fn screen_lines(&self) -> usize {
        self.lines as usize
    }

    fn columns(&self) -> usize {
        self.columns as usize
    }
}

impl From<Size> for WindowSize {
    fn from(size: Size) -> Self {
        WindowSize {
            num_lines: size.lines,
            num_cols: size.columns,
            cell_width: CELL.0,
            cell_height: CELL.1,
        }
    }
}

/// What the terminal tells helix: there is something new to draw, the program wants an
/// answer, the program is gone.
#[derive(Clone)]
struct Listener {
    /// Set once the event loop exists: answers go through it.
    sender: Arc<Mutex<Option<EventLoopSender>>>,
    exited: Arc<AtomicBool>,
    size: Arc<Mutex<Size>>,
    /// The default text and background colors, for programs that ask what they are.
    colors: Arc<Mutex<(Rgb, Rgb)>>,
    /// Asks helix to draw again (from the terminal's thread).
    redraw: Arc<dyn Fn() + Send + Sync>,
}

impl Listener {
    fn write(&self, text: String) {
        if let Some(sender) = &*self.sender.lock().unwrap() {
            let _ = sender.send(Msg::Input(Cow::Owned(text.into_bytes())));
        }
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup | Event::MouseCursorDirty => (self.redraw)(),
            Event::PtyWrite(text) => self.write(text),
            Event::ColorRequest(index, format) => {
                let (fg, bg) = *self.colors.lock().unwrap();
                let rgb = match index {
                    256 => fg,
                    257 => bg,
                    index => palette(index),
                };
                self.write(format(rgb));
            }
            Event::TextAreaSizeRequest(format) => {
                let size = *self.size.lock().unwrap();
                self.write(format(size.into()));
            }
            Event::Exit | Event::ChildExit(_) => {
                self.exited.store(true, Ordering::Relaxed);
                (self.redraw)();
            }
            _ => {}
        }
    }
}

/// xterm's colors, for a program asking about one by number.
fn palette(index: usize) -> Rgb {
    const BASE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 0, 0),
        (0, 205, 0),
        (205, 205, 0),
        (0, 0, 238),
        (205, 0, 205),
        (0, 205, 205),
        (229, 229, 229),
        (127, 127, 127),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (92, 92, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    let (r, g, b) = match index {
        0..16 => BASE[index],
        16..232 => {
            let level = |n: usize| if n == 0 { 0 } else { (55 + n * 40) as u8 };
            let n = index - 16;
            (level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        232..256 => {
            let gray = (8 + (index - 232) * 10) as u8;
            (gray, gray, gray)
        }
        _ => (0, 0, 0),
    };
    Rgb { r, g, b }
}

pub struct Terminal {
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    listener: Listener,
    size: Size,
}

impl Terminal {
    /// Runs `program` with `args` in `cwd`, in a terminal `columns` × `lines` big, with `env`
    /// added to helix's environment.
    pub fn spawn(
        program: &str,
        args: &[String],
        cwd: &Path,
        env: HashMap<String, String>,
        columns: u16,
        lines: u16,
    ) -> std::io::Result<Self> {
        let size = Size {
            columns: columns.max(2),
            lines: lines.max(2),
        };
        let listener = Listener {
            sender: Arc::new(Mutex::new(None)),
            exited: Arc::new(AtomicBool::new(false)),
            size: Arc::new(Mutex::new(size)),
            redraw: Arc::new(helix_event::redraw_requester()),
            colors: Arc::new(Mutex::new((
                Rgb {
                    r: 220,
                    g: 220,
                    b: 220,
                },
                Rgb {
                    r: 24,
                    g: 24,
                    b: 24,
                },
            ))),
        };
        let config = Config {
            // No scrollback: the programs here draw full screens.
            scrolling_history: 0,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let mut env = env;
        env.entry("TERM".into())
            .or_insert_with(|| "xterm-256color".into());
        env.entry("COLORTERM".into())
            .or_insert_with(|| "truecolor".into());
        let options = tty::Options {
            shell: Some(tty::Shell::new(program.to_string(), args.to_vec())),
            working_directory: Some(cwd.to_path_buf()),
            drain_on_exit: false,
            env,
        };
        let pty = tty::new(&options, size.into(), 0)?;
        let event_loop = EventLoop::new(term.clone(), listener.clone(), pty, false, false)?;
        let sender = event_loop.channel();
        *listener.sender.lock().unwrap() = Some(sender.clone());
        event_loop.spawn();
        Ok(Self {
            term,
            sender,
            listener,
            size,
        })
    }

    /// Whether the program has ended.
    pub fn exited(&self) -> bool {
        self.listener.exited.load(Ordering::Relaxed)
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let _ = self.sender.send(Msg::Input(bytes.into()));
    }

    /// Makes it `columns` × `lines` big, if it isn't.
    pub fn resize(&mut self, columns: u16, lines: u16) {
        let size = Size {
            columns: columns.max(2),
            lines: lines.max(2),
        };
        if size == self.size {
            return;
        }
        self.size = size;
        *self.listener.size.lock().unwrap() = size;
        self.term.lock().resize(size);
        let _ = self.sender.send(Msg::Resize(size.into()));
    }

    fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Passes `key` on. Whether it means anything to a terminal.
    pub fn key(&self, key: KeyEvent) -> bool {
        match encode_key(key, self.mode().contains(TermMode::APP_CURSOR)) {
            Some(bytes) => {
                self.write(bytes);
                true
            }
            None => false,
        }
    }

    /// Pastes `text`, bracketed if the program asked for that.
    pub fn paste(&self, text: &str) {
        if self.mode().contains(TermMode::BRACKETED_PASTE) {
            self.write(format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes());
        } else {
            self.write(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
        }
    }

    /// Passes a mouse event at (`column`, `line`) in the terminal on, if the program listens
    /// to the mouse. Scrolling becomes arrow keys if it doesn't.
    pub fn mouse(&self, event: &MouseEvent, column: u16, line: u16) {
        let mode = self.mode();
        let reports = mode.intersects(TermMode::MOUSE_MODE);
        if !reports {
            let arrow = match event.kind {
                MouseEventKind::ScrollUp => "\x1b[A",
                MouseEventKind::ScrollDown => "\x1b[B",
                _ => return,
            };
            self.write(arrow.repeat(3).into_bytes());
            return;
        }
        let button = |button: MouseButton| match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
        };
        let (code, press) = match event.kind {
            MouseEventKind::Down(b) => (button(b), true),
            MouseEventKind::Up(b) => (button(b), false),
            MouseEventKind::Drag(b)
                if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) =>
            {
                (button(b) + 32, true)
            }
            MouseEventKind::ScrollUp => (64, true),
            MouseEventKind::ScrollDown => (65, true),
            _ => return,
        };
        let (x, y) = (column + 1, line + 1);
        let bytes = if mode.contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{code};{x};{y}{}", if press { 'M' } else { 'm' }).into_bytes()
        } else {
            // The old encoding: a release is button 3, numbers past 223 don't fit.
            let code = if press { code } else { 3 };
            let byte = |n: u16| (n.min(223) + 32) as u8;
            vec![0x1b, b'[', b'M', (code + 32) as u8, byte(x), byte(y)]
        };
        self.write(bytes);
    }

    /// Draws it in `area`; `default` is the style of cells with the terminal's default colors.
    /// Cells with `hide`'s background are drawn as default ones, and the rounded ends drawn
    /// in it (a text-colored highlight goes, its text stays).
    pub fn render(&self, area: Rect, surface: &mut Surface, default: Style, hide: Option<Color>) {
        if let (Some(Color::Rgb(r, g, b)), Some(Color::Rgb(br, bg, bb))) = (default.fg, default.bg)
        {
            *self.listener.colors.lock().unwrap() = (
                Rgb { r, g, b },
                Rgb {
                    r: br,
                    g: bg,
                    b: bb,
                },
            );
        }
        surface.clear_with(area, default);
        let term = self.term.lock();
        let content = term.renderable_content();
        let colors = content.colors;
        let color = |color: TermColor, default: Option<Color>| -> Option<Color> {
            Some(match color {
                TermColor::Spec(Rgb { r, g, b }) => Color::Rgb(r, g, b),
                TermColor::Indexed(index) => match colors[index as usize] {
                    // The program set this color itself.
                    Some(Rgb { r, g, b }) => Color::Rgb(r, g, b),
                    None => indexed(index),
                },
                TermColor::Named(named) => match named {
                    NamedColor::Foreground
                    | NamedColor::Background
                    | NamedColor::BrightForeground
                    | NamedColor::DimForeground
                    | NamedColor::Cursor => return default,
                    named => match colors[named] {
                        Some(Rgb { r, g, b }) => Color::Rgb(r, g, b),
                        None => indexed(dim_to_normal(named) as u8),
                    },
                },
            })
        };
        for indexed in content.display_iter {
            let (line, column) = (indexed.point.line.0, indexed.point.column.0);
            if line < 0 || line as u16 >= area.height || column as u16 >= area.width {
                continue;
            }
            let cell = indexed.cell;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let (mut fg, mut bg) = (color(cell.fg, default.fg), color(cell.bg, default.bg));
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
                fg = fg.or(default.bg);
                bg = bg.or(default.fg);
            }
            let mut c = if cell.c == '\0' { ' ' } else { cell.c };
            let mut plain = false;
            if let Some(hide) = hide {
                if bg == Some(hide) {
                    (fg, bg) = (default.fg, default.bg);
                    plain = true;
                } else if fg == Some(hide) && (bg.is_none() || bg == default.bg) {
                    c = ' ';
                }
            }
            let mut modifier = Modifier::empty();
            for (flag, m) in [
                (Flags::BOLD, Modifier::BOLD),
                (Flags::ITALIC, Modifier::ITALIC),
                (Flags::DIM, Modifier::DIM),
                (Flags::STRIKEOUT, Modifier::CROSSED_OUT),
                (Flags::HIDDEN, Modifier::HIDDEN),
            ] {
                if cell.flags.contains(flag) && !(plain && m == Modifier::BOLD) {
                    modifier |= m;
                }
            }
            if matches!(cell.fg, TermColor::Named(named) if is_dim(named)) {
                modifier |= Modifier::DIM;
            }
            let mut style = Style::default().add_modifier(modifier);
            style.fg = fg;
            style.bg = bg;
            if cell.flags.intersects(Flags::ALL_UNDERLINES) {
                style = style.underline_style(helix_view::graphics::UnderlineStyle::Line);
            }
            let (x, y) = (area.x + column as u16, area.y + line as u16);
            let surface_cell = &mut surface[(x, y)];
            surface_cell.set_char(c);
            surface_cell.set_style(style);
        }
    }

    /// Where its cursor is in `area`, when the program shows it.
    pub fn cursor(&self, area: Rect) -> (Option<helix_core::Position>, CursorKind) {
        let term = self.term.lock();
        if !term.mode().contains(TermMode::SHOW_CURSOR) {
            return (None, CursorKind::Hidden);
        }
        let point = term.renderable_content().cursor.point;
        let (line, column) = (point.line.0, point.column.0);
        if line < 0 || line as u16 >= area.height || column as u16 >= area.width {
            return (None, CursorKind::Hidden);
        }
        (
            Some(helix_core::Position::new(
                (area.y as i32 + line) as usize,
                area.x as usize + column,
            )),
            CursorKind::Block,
        )
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // The event loop ends, and the pseudo-terminal with it: the program gets a hangup.
        let _ = self.sender.send(Msg::Shutdown);
    }
}

/// A 256-color number in helix's terms: the first 16 the terminal's own colors.
fn indexed(index: u8) -> Color {
    match index {
        0 => Color::Black,
        1 => Color::Red,
        2 => Color::Green,
        3 => Color::Yellow,
        4 => Color::Blue,
        5 => Color::Magenta,
        6 => Color::Cyan,
        // helix's Gray is the bright black, its LightGray the white.
        7 => Color::LightGray,
        8 => Color::Gray,
        9 => Color::LightRed,
        10 => Color::LightGreen,
        11 => Color::LightYellow,
        12 => Color::LightBlue,
        13 => Color::LightMagenta,
        14 => Color::LightCyan,
        15 => Color::White,
        n => Color::Indexed(n),
    }
}

fn is_dim(named: NamedColor) -> bool {
    (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&(named as usize))
}

/// A dim color's normal one (drawn dimmed).
fn dim_to_normal(named: NamedColor) -> usize {
    if is_dim(named) {
        named as usize - NamedColor::DimBlack as usize
    } else {
        named as usize
    }
}

/// The bytes a terminal sends for `key` (xterm's, without the kitty keyboard protocol).
/// `app_cursor`: the program asked for the arrows' application mode.
pub fn encode_key(key: KeyEvent, app_cursor: bool) -> Option<Vec<u8>> {
    let mods = key.modifiers;
    let alt = mods.contains(KeyModifiers::ALT);
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    let shift = mods.contains(KeyModifiers::SHIFT);
    // xterm's modifier number: 1 + shift + 2·alt + 4·ctrl.
    let modifier = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    let with_alt = |mut bytes: Vec<u8>| {
        if alt {
            bytes.insert(0, 0x1b);
        }
        bytes
    };
    // `ESC [ … letter`, or `ESC O letter` without modifiers in application mode.
    let cursor = |letter: char, ss3: bool| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{letter}").into_bytes()
        } else if ss3 {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    };
    let tilde = |n: u8| {
        if modifier > 1 {
            format!("\x1b[{n};{modifier}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    Some(match key.code {
        KeyCode::Char(c) if ctrl => {
            let byte = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as u8 - b'a' + 1,
                '@' | ' ' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '7' | '-' => 0x1f,
                '?' | '8' => 0x7f,
                _ => return None,
            };
            with_alt(vec![byte])
        }
        KeyCode::Char(c) => with_alt(c.to_string().into_bytes()),
        KeyCode::Enter => with_alt(b"\r".to_vec()),
        KeyCode::Tab if shift => b"\x1b[Z".to_vec(),
        KeyCode::Tab => with_alt(b"\t".to_vec()),
        KeyCode::Backspace if ctrl => with_alt(vec![0x08]),
        KeyCode::Backspace => with_alt(vec![0x7f]),
        KeyCode::Esc => with_alt(vec![0x1b]),
        KeyCode::Up => cursor('A', app_cursor),
        KeyCode::Down => cursor('B', app_cursor),
        KeyCode::Right => cursor('C', app_cursor),
        KeyCode::Left => cursor('D', app_cursor),
        KeyCode::Home => cursor('H', app_cursor),
        KeyCode::End => cursor('F', app_cursor),
        KeyCode::Insert => tilde(2),
        KeyCode::Delete => tilde(3),
        KeyCode::PageUp => tilde(5),
        KeyCode::PageDown => tilde(6),
        KeyCode::F(n @ 1..=4) => cursor((b'P' + n - 1) as char, true),
        KeyCode::F(n @ 5..=12) => tilde([15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5]),
        _ => return None,
    })
}

#[cfg(test)]
mod test {
    use super::*;
    use helix_view::input::parse_macro;

    fn bytes(keys: &str, app_cursor: bool) -> Vec<u8> {
        parse_macro(keys)
            .unwrap()
            .into_iter()
            .flat_map(|key| encode_key(key, app_cursor).unwrap())
            .collect()
    }

    #[test]
    fn keys_become_what_a_terminal_sends() {
        assert_eq!(b"jk".to_vec(), bytes("jk", false));
        assert_eq!(
            b"\r\x1b\x7f\t".to_vec(),
            bytes("<ret><esc><backspace><tab>", false)
        );
        assert_eq!(vec![0x03, 0x1b, b'x'], bytes("<C-c><A-x>", false));
        assert_eq!(b"\x1b[A\x1b[1;5C".to_vec(), bytes("<up><C-right>", false));
        // the arrows in application mode, as yazi and less ask for
        assert_eq!(b"\x1bOB".to_vec(), bytes("<down>", true));
        assert_eq!(
            b"\x1b[5~\x1b[3~\x1bOP\x1b[15~".to_vec(),
            bytes("<pageup><del><F1><F5>", false)
        );
    }

    #[test]
    fn a_program_draws_in_it() {
        let terminal = Terminal::spawn(
            "sh",
            &["-c".into(), "printf 'order 42 shipped'; sleep 5".into()],
            &std::env::temp_dir(),
            HashMap::new(),
            30,
            4,
        )
        .unwrap();
        let area = Rect::new(0, 0, 30, 4);
        let mut surface = Surface::empty(area);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let text = loop {
            terminal.render(area, &mut surface, Style::default(), None);
            let text: String = (0..30)
                .map(|x| surface[(x, 0)].symbol.to_string())
                .collect();
            if text.starts_with("order 42 shipped") || std::time::Instant::now() > deadline {
                break text;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(text.starts_with("order 42 shipped"), "{text:?}");
        assert!(!terminal.exited());
    }
}
