//! Peek: a definition's code in a card under the cursor, without leaving the file. Enter goes
//! there, Esc closes, Alt-n / Alt-p go through the places when there are several.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use helix_core::unicode::width::UnicodeWidthStr;
use helix_view::graphics::{Modifier, Rect};
use helix_view::input::Event;
use helix_view::{Editor, Theme};
use tui::buffer::Buffer as Surface;
use tui::text::{Span, Spans};

use crate::compositor::{Component, Context, EventResult};
use crate::ui::{frame, markdown::highlighted_code_block};
use crate::{alt, key};

/// Lines shown above the place.
const ABOVE: usize = 2;
/// Lines shown from the place on.
const BELOW: usize = 25;
/// The widest the card is.
const MAX_WIDTH: u16 = 100;

/// A place to peek at: a file and a line in it (from 0).
#[derive(Debug, Clone)]
pub struct PeekItem {
    pub path: PathBuf,
    pub line: usize,
}

/// A place's lines, ready to draw.
struct Loaded {
    title: String,
    /// The number of the first line shown (from 0).
    first: usize,
    lines: Vec<Spans<'static>>,
}

pub struct Peek {
    loaded: Vec<Loaded>,
    items: Vec<PeekItem>,
    index: usize,
    jump: Jump,
}

/// Goes to the place at the index it's given.
type Jump = Rc<dyn Fn(&mut Editor, usize)>;

/// The lines shown around `line` of `total`: from a little above to a screenful below.
pub fn window(line: usize, total: usize) -> std::ops::Range<usize> {
    let line = line.min(total.saturating_sub(1));
    line.saturating_sub(ABOVE)..(line + BELOW).min(total)
}

/// `path:line` (from 1), relative to the working directory when it's inside it.
pub fn title(path: &Path, line: usize) -> String {
    let cwd = helix_stdx::env::current_working_dir();
    let shown = path.strip_prefix(&cwd).unwrap_or(path);
    format!("{}:{}", shown.display(), line + 1)
}

impl Peek {
    pub const ID: &'static str = "peek";

    /// `jump` goes to the item at the index it's given.
    pub fn new(
        editor: &Editor,
        items: Vec<PeekItem>,
        jump: impl Fn(&mut Editor, usize) + 'static,
    ) -> Self {
        let loaded = items.iter().map(|item| load(editor, item)).collect();
        Self {
            loaded,
            items,
            index: 0,
            jump: Rc::new(jump),
        }
    }

    fn current(&self) -> &Loaded {
        &self.loaded[self.index]
    }

    fn number_width(&self) -> u16 {
        let loaded = self.current();
        (loaded.first + loaded.lines.len()).to_string().len() as u16
    }
}

fn load(editor: &Editor, item: &PeekItem) -> Loaded {
    let text = match editor.document_by_path(&item.path) {
        Some(doc) => Ok(doc.text().to_string()),
        None => std::fs::read_to_string(&item.path),
    };
    let title = title(&item.path, item.line);
    let text = match text {
        Ok(text) => text,
        Err(err) => {
            return Loaded {
                title,
                first: 0,
                lines: vec![Spans::from(format!("Can't read the file: {err}"))],
            }
        }
    };
    let all: Vec<&str> = text.lines().collect();
    let range = window(item.line, all.len());
    let first = range.start;
    let shown = all[range].join("\n");
    let loader = editor.syn_loader.load();
    let language = loader
        .language_for_filename(&item.path)
        .map(|language| loader.language(language).config().language_id.clone())
        .unwrap_or_default();
    let highlighted = highlighted_code_block(&shown, &language, Some(&editor.theme), &loader, None);
    let lines = highlighted
        .lines
        .into_iter()
        .map(|line| {
            Spans::from(
                line.0
                    .into_iter()
                    .map(|span| Span::styled(span.content.into_owned(), span.style))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    Loaded {
        title,
        first,
        lines,
    }
}

impl Component for Peek {
    fn handle_event(&mut self, event: &Event, _cx: &mut Context) -> EventResult {
        let Event::Key(key) = event else {
            return EventResult::Ignored(None);
        };
        match *key {
            key!(Enter) => {
                let jump = self.jump.clone();
                let index = self.index;
                EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                    compositor.remove(Self::ID);
                    jump(cx.editor, index);
                })))
            }
            alt!('n') => {
                self.index = (self.index + 1) % self.items.len();
                EventResult::Consumed(None)
            }
            alt!('p') => {
                self.index = self.index.checked_sub(1).unwrap_or(self.items.len() - 1);
                EventResult::Consumed(None)
            }
            _ => EventResult::Ignored(None),
        }
    }

    fn required_size(&mut self, viewport: (u16, u16)) -> Option<(u16, u16)> {
        let loaded = self.current();
        let code_width = loaded
            .lines
            .iter()
            .map(|line| line.width() as u16)
            .max()
            .unwrap_or(0);
        // A column and a row of margin all round: the card's edges are drawn there.
        let width = (self.number_width() + 2 + code_width + 2)
            .max(loaded.title.width() as u16 + 8)
            .min(MAX_WIDTH)
            .min(viewport.0);
        // the title, the rule under it, the lines
        let height = 2 + loaded.lines.len() as u16 + 2;
        Some((width, height))
    }

    fn render(&mut self, area: Rect, surface: &mut Surface, cx: &mut Context) {
        // Inside the card's edges.
        let area = area.inner(helix_view::graphics::Margin::all(1));
        if area.height == 0 {
            return;
        }
        let theme: &Theme = &cx.editor.theme;
        let card = frame::card_style(theme, theme.get("ui.popup"));
        let dim = card.add_modifier(Modifier::DIM);
        let loaded = self.current();

        // -- Title: where it is, and which of how many.
        surface.set_stringn(
            area.x,
            area.y,
            &loaded.title,
            area.width as usize,
            card.add_modifier(Modifier::BOLD),
        );
        if self.items.len() > 1 {
            let count = format!("{}/{}", self.index + 1, self.items.len());
            let x = area.right().saturating_sub(count.len() as u16);
            surface.set_string(x, area.y, &count, dim);
        }
        if area.height < 2 {
            return;
        }
        frame::rule(
            surface,
            area.clip_top(1).with_height(1),
            frame::rule_style(theme, card),
        );

        // -- The lines, numbered, the place itself marked.
        let body = area.clip_top(2);
        let number_width = self.number_width();
        let target = self.items[self.index].line;
        let scroll = cx.scroll.unwrap_or(0);
        let selected = theme.get("ui.cursorline.primary");
        let accent = frame::accent_color(theme);
        for (row, (i, line)) in loaded
            .lines
            .iter()
            .enumerate()
            .skip(scroll)
            .take(body.height as usize)
            .enumerate()
        {
            let y = body.y + row as u16;
            let number = loaded.first + i;
            let row_area = Rect::new(body.x, y, body.width, 1);
            if number == target {
                frame::selection_bar(surface, row_area, card.patch(selected), accent);
            }
            let style = if number == target { card } else { dim };
            surface.set_string(
                body.x + 1,
                y,
                &format!("{:>width$}", number + 1, width = number_width as usize),
                style,
            );
            let x = body.x + 1 + number_width + 1;
            surface.set_spans(x, y, line, body.right().saturating_sub(x));
        }
    }

    fn id(&self) -> Option<&'static str> {
        Some(Self::ID)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn the_window_starts_a_little_above_and_stops_at_the_end() {
        assert_eq!(38..65, window(40, 200));
        assert_eq!(0..26, window(1, 200));
        assert_eq!(8..12, window(10, 12));
        assert_eq!(0..0, window(0, 0));
    }

    #[test]
    fn the_title_is_relative_to_the_working_directory() {
        let cwd = helix_stdx::env::current_working_dir();
        assert_eq!(
            "src/shop.py:13",
            title(&cwd.join("src").join("shop.py"), 12)
        );
        assert_eq!("/usr/lib/x.py:1", title(Path::new("/usr/lib/x.py"), 0));
    }
}
