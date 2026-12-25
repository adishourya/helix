//! A card that asks before doing something: a title, a few lines, and the keys to answer with.
//! It takes every key while it's up; Enter picks the first choice, Esc cancels.

use helix_core::unicode::width::UnicodeWidthStr;
use helix_view::graphics::{Modifier, Rect};
use helix_view::input::{Event, KeyCode};

use crate::compositor::{self, Component, Compositor, Context, EventResult};
use crate::key;
use crate::ui::frame;
use tui::buffer::Buffer as Surface;

/// What a choice does: given the compositor's context once the card is gone. `None` cancels.
pub type Action = Box<dyn FnOnce(&mut compositor::Context)>;

pub struct Choice {
    pub key: char,
    pub label: String,
    pub action: Option<Action>,
}

impl Choice {
    pub fn new(
        key: char,
        label: impl Into<String>,
        action: impl FnOnce(&mut Context) + 'static,
    ) -> Self {
        Self {
            key,
            label: label.into(),
            action: Some(Box::new(action)),
        }
    }

    pub fn cancel(key: char, label: impl Into<String>) -> Self {
        Self {
            key,
            label: label.into(),
            action: None,
        }
    }
}

pub struct Confirm {
    id: &'static str,
    title: String,
    lines: Vec<String>,
    choices: Vec<Choice>,
}

/// The space between the choices in the last row.
const CHOICE_GAP: u16 = 3;

impl Confirm {
    pub fn new(
        id: &'static str,
        title: impl Into<String>,
        lines: Vec<String>,
        choices: Vec<Choice>,
    ) -> Self {
        Self {
            id,
            title: title.into(),
            lines,
            choices,
        }
    }

    /// `key label   key label …`: its width.
    fn choices_width(&self) -> u16 {
        self.choices
            .iter()
            .map(|choice| 3 + 1 + choice.label.width() as u16)
            .sum::<u16>()
            + (self.choices.len() as u16).saturating_sub(1) * CHOICE_GAP
    }

    fn answer(&mut self, index: Option<usize>) -> EventResult {
        let id = self.id;
        let action = index.and_then(|index| self.choices.get_mut(index)?.action.take());
        EventResult::Consumed(Some(Box::new(move |compositor: &mut Compositor, cx| {
            compositor.remove(id);
            if let Some(action) = action {
                action(cx);
            }
        })))
    }
}

impl Component for Confirm {
    fn handle_event(&mut self, event: &Event, _cx: &mut Context) -> EventResult {
        let Event::Key(key) = event else {
            // Modal: nothing else happens while it asks.
            return EventResult::Consumed(None);
        };
        match *key {
            key!(Enter) => self.answer(Some(0)),
            key!(Esc) => self.answer(None),
            _ => match key.code {
                KeyCode::Char(c) => match self.choices.iter().position(|choice| choice.key == c) {
                    Some(index) => self.answer(Some(index)),
                    None => EventResult::Consumed(None),
                },
                _ => EventResult::Consumed(None),
            },
        }
    }

    fn render(&mut self, viewport: Rect, surface: &mut Surface, cx: &mut Context) {
        let theme = &cx.editor.theme;
        let card = frame::card_style(theme, theme.get("ui.popup"));
        let keycap = frame::keycap_style(theme, card);
        let dim = card.add_modifier(Modifier::DIM);

        let text_width = self
            .lines
            .iter()
            .map(|line| line.width() as u16)
            .chain([self.title.width() as u16, self.choices_width()])
            .max()
            .unwrap_or(0);
        // the padding, a cell of air each side
        let width = (text_width + 6).min(viewport.width);
        // the title, a rule, the lines, a blank row, the choices, the padding
        let body = if self.lines.is_empty() {
            0
        } else {
            self.lines.len() as u16 + 1
        };
        let height = (2 + body + 1 + 2).min(viewport.height);
        let area = Rect::new(
            viewport.x + viewport.width.saturating_sub(width) / 2,
            viewport.y + viewport.height.saturating_sub(height) / 3,
            width,
            height,
        );
        let inner = frame::card(surface, area, card, theme, cx.editor.config().popup.shadow)
            .inner(helix_view::graphics::Margin::horizontal(1));
        if inner.height == 0 {
            return;
        }
        let room = inner.width as usize;
        surface.set_stringn(
            inner.x,
            inner.y,
            &self.title,
            room,
            card.add_modifier(Modifier::BOLD),
        );
        let mut y = inner.y + 1;
        if !self.lines.is_empty() && y < inner.bottom() {
            frame::rule(
                surface,
                Rect::new(inner.x, y, inner.width, 1),
                frame::rule_style(theme, card),
            );
            y += 1;
            for line in &self.lines {
                if y >= inner.bottom() {
                    break;
                }
                surface.set_stringn(inner.x, y, line, room, card);
                y += 1;
            }
        }
        // The choices on the last row.
        let y = inner.bottom().saturating_sub(1).max(y);
        let mut x = inner.x;
        for (i, choice) in self.choices.iter().enumerate() {
            if i > 0 {
                x += CHOICE_GAP;
            }
            let key = choice.key.to_string();
            x += frame::keycap(surface, x, y, &key, keycap, inner.right().saturating_sub(x));
            x += 1;
            let style = if choice.action.is_some() { card } else { dim };
            x = surface
                .set_stringn(
                    x,
                    y,
                    &choice.label,
                    inner.right().saturating_sub(x) as usize,
                    style,
                )
                .0;
        }
    }

    fn id(&self) -> Option<&'static str> {
        Some(self.id)
    }
}
