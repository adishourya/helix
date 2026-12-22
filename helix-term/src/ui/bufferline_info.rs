//! The right end of the bufferline: `search · 144 fps · 1.2 MB` (`editor.bufferline-info`).
//!
//! - `search` opens a menu of the searches: in the buffer, in the open buffers, in the project.
//! - fps: the frames helix drew in the last second. Helix draws only when something changes, so
//!   once it is idle the last busy value stays, dimmed.
//! - size: the current buffer's text, unsaved changes included.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use helix_view::editor::BufferlineInfo;
use helix_view::graphics::{Modifier, Rect};
use helix_view::{doc, view, Editor};
use tui::buffer::Buffer as Surface;

use crate::commands::{self, MappableCommand};
use crate::compositor::{Component, Context, Event, EventResult};
use crate::ui::{self, menu::Item};

const SEPARATOR: &str = " · ";
/// Fewer frames than this in the last second is idle, not a frame rate.
const BUSY_FRAMES: usize = 3;
const WINDOW: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
pub struct FrameCounter {
    frames: VecDeque<Instant>,
    /// The frame rate of the last busy second.
    last_busy: Option<usize>,
}

impl FrameCounter {
    /// Counts a frame drawn at `now`; gives the frame rate to show and whether it is live.
    pub fn frame(&mut self, now: Instant) -> (Option<usize>, bool) {
        self.frames.push_back(now);
        while self
            .frames
            .front()
            .is_some_and(|t| now.duration_since(*t) > WINDOW)
        {
            self.frames.pop_front();
        }
        let count = self.frames.len();
        if count >= BUSY_FRAMES {
            self.last_busy = Some(count);
            (Some(count), true)
        } else {
            (self.last_busy, false)
        }
    }
}

pub fn format_size(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    let bytes_f = bytes as f64;
    let (value, unit) = if bytes_f < KB {
        return format!("{bytes} B");
    } else if bytes_f < KB * KB {
        (bytes_f / KB, "KB")
    } else if bytes_f < KB * KB * KB {
        (bytes_f / (KB * KB), "MB")
    } else {
        (bytes_f / (KB * KB * KB), "GB")
    };
    if value < 10.0 {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.0} {unit}")
    }
}

/// Draws the info at the right end of `row`; gives the columns of `search`, if shown.
pub fn render(
    editor: &Editor,
    items: &[BufferlineInfo],
    fps: (Option<usize>, bool),
    row: Rect,
    surface: &mut Surface,
) -> Option<std::ops::Range<u16>> {
    let style = editor
        .theme
        .try_get("ui.bufferline")
        .unwrap_or_else(|| editor.theme.get("ui.statusline.inactive"));
    let background = editor
        .theme
        .try_get("ui.bufferline.background")
        .unwrap_or_else(|| editor.theme.get("ui.statusline"));
    let idle = style.add_modifier(Modifier::DIM);

    let parts: Vec<(String, helix_view::graphics::Style, bool)> = items
        .iter()
        .map(|item| match item {
            BufferlineInfo::Search => ("search".to_string(), style, true),
            BufferlineInfo::Fps => {
                let (rate, live) = fps;
                let text = rate.map_or_else(|| "– fps".to_string(), |rate| format!("{rate} fps"));
                (text, if live { style } else { idle }, false)
            }
            BufferlineInfo::Size => {
                let doc = doc!(editor, &view!(editor).doc);
                (format_size(doc.text().len_bytes()), style, false)
            }
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    let width: usize = parts
        .iter()
        .map(|(text, ..)| text.chars().count())
        .sum::<usize>()
        + SEPARATOR.chars().count() * (parts.len() - 1)
        + 2;
    let width = width as u16;
    if width + 10 > row.width {
        return None;
    }
    let area = Rect::new(row.right() - width, row.y, width, 1);
    surface.clear_with(area, background);
    let mut x = area.x + 1;
    let mut search = None;
    for (i, (text, part_style, is_search)) in parts.iter().enumerate() {
        if i > 0 {
            x = surface.set_stringn(x, row.y, SEPARATOR, usize::MAX, idle).0;
        }
        let start = x;
        x = surface
            .set_stringn(x, row.y, text, usize::MAX, *part_style)
            .0;
        if *is_search {
            search = Some(start..x);
        }
    }
    search
}

#[derive(Clone, Copy)]
struct Search {
    label: &'static str,
    keys: &'static str,
    command: fn() -> MappableCommand,
}

impl Item for Search {
    type Data = ();
    fn format(&self, _data: &Self::Data) -> tui::widgets::Row<'_> {
        tui::widgets::Row::new(vec![self.label, self.keys])
    }
}

const SEARCHES: [Search; 3] = [
    Search {
        label: "Current buffer",
        keys: "/",
        command: || MappableCommand::search,
    },
    Search {
        label: "Open buffers",
        keys: "",
        command: || MappableCommand::global_search_buffers,
    },
    Search {
        label: "Project",
        keys: "space /",
        command: || MappableCommand::global_search,
    },
];

/// The menu `search` opens. Runs the chosen search as if its key was pressed.
pub struct SearchMenu {
    select: ui::Select<Search>,
    chosen: Rc<Cell<Option<usize>>>,
}

impl SearchMenu {
    pub fn new() -> Self {
        let chosen = Rc::new(Cell::new(None));
        let on_choose = chosen.clone();
        let select = ui::Select::new("Search", SEARCHES, (), move |_editor, item, event| {
            if event == ui::PromptEvent::Validate {
                let index = SEARCHES.iter().position(|s| s.label == item.label);
                on_choose.set(index);
            }
        });
        Self { select, chosen }
    }
}

impl Default for SearchMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl Component for SearchMenu {
    fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        let result = self.select.handle_event(event, cx);
        let Some(index) = self.chosen.take() else {
            return result;
        };
        let command = (SEARCHES[index].command)();
        let run: crate::compositor::Callback = Box::new(move |compositor, cx| {
            let mut ctx = commands::Context {
                register: None,
                count: None,
                editor: cx.editor,
                callback: Vec::new(),
                on_next_key_callback: None,
                jobs: cx.jobs,
            };
            command.execute(&mut ctx);
            let callbacks = std::mem::take(&mut ctx.callback);
            for callback in callbacks {
                callback(compositor, cx);
            }
        });
        // The menu closes itself (its callback), then the search starts.
        match result {
            EventResult::Consumed(Some(close)) | EventResult::Ignored(Some(close)) => {
                EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                    close(compositor, cx);
                    run(compositor, cx);
                })))
            }
            _ => EventResult::Consumed(Some(run)),
        }
    }

    fn required_size(&mut self, viewport: (u16, u16)) -> Option<(u16, u16)> {
        self.select.required_size(viewport)
    }

    fn render(&mut self, area: Rect, surface: &mut Surface, cx: &mut Context) {
        self.select.render(area, surface, cx)
    }

    fn cursor(
        &self,
        area: Rect,
        editor: &Editor,
    ) -> (
        Option<helix_core::Position>,
        helix_view::graphics::CursorKind,
    ) {
        self.select.cursor(area, editor)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(format_size(812), "812 B");
        assert_eq!(format_size(860_000), "840 KB");
        assert_eq!(format_size(1_250_000), "1.2 MB");
        assert_eq!(format_size(12 * 1024 * 1024), "12 MB");
    }

    #[test]
    fn idle_keeps_the_last_busy_rate() {
        let mut counter = FrameCounter::default();
        let start = Instant::now();
        assert_eq!(counter.frame(start), (None, false));
        for i in 1..60 {
            counter.frame(start + Duration::from_millis(i * 16));
        }
        assert_eq!(
            counter.frame(start + Duration::from_millis(960)),
            (Some(61), true)
        );
        // A key press two seconds later: one frame, so idle; the busy rate stays.
        assert_eq!(
            counter.frame(start + Duration::from_secs(3)),
            (Some(61), false)
        );
    }
}
