use crate::compositor::{Component, Context};
use helix_core::unicode::width::UnicodeWidthStr;
use helix_view::graphics::{Margin, Modifier, Rect};
use helix_view::info::Info;
use tui::buffer::Buffer as Surface;
use tui::text::Text;
use tui::widgets::{Block, Paragraph, Widget};

use super::frame;

impl Component for Info {
    fn render(&mut self, viewport: Rect, surface: &mut Surface, cx: &mut Context) {
        if cx.editor.config().fancy {
            return render_card(self, viewport, surface, cx);
        }
        let text_style = cx.editor.theme.get("ui.text.info");
        let popup_style = cx.editor.theme.get("ui.popup.info");

        // Calculate the area of the terminal to modify. Because we want to
        // render at the bottom right, we use the viewport's width and height
        // which evaluate to the most bottom right coordinate.
        let width = self.width + 2 + 2; // +2 for border, +2 for margin
        let height = self.height + 2; // +2 for border
        let area = viewport.intersection(Rect::new(
            viewport.width.saturating_sub(width),
            viewport.height.saturating_sub(height + 2), // +2 for statusline
            width,
            height,
        ));
        surface.clear_with(area, popup_style);

        let block = Block::bordered()
            .title(self.title.as_ref())
            .border_style(popup_style);

        let margin = Margin::horizontal(1);
        let inner = block.inner(area).inner(margin);
        block.render(area, surface);

        Paragraph::new(&Text::from(self.text.as_str()))
            .style(text_style)
            .render(inner, surface);

        if cx.editor.config().popup.shadow {
            super::frame::shadow(surface, area, &cx.editor.theme);
        }
    }
}

/// Between the columns of keys.
const COLUMN_GAP: u16 = 3;
/// Between a row's keys and its description.
const KEYS_GAP: u16 = 2;
/// Between the keys of a row that do the same.
const KEY_SEPARATOR: &str = " · ";

/// The key info box as a card at the bottom right (`editor.fancy`): the keys pressed so far and
/// the title on top, then each key as a key cap beside what it does, groups (keys that lead to
/// more keys) marked, in columns when there are many. Other info boxes (registers) show their
/// text on the card.
/// Where a column of the key info card is, from the left of the body.
struct Column {
    left: u16,
    /// The width of its keys.
    keys: u16,
    width: u16,
}

/// The fewest cells of keys a row shows before the shorter of its aliases alone are shown.
const KEYS_MAX: usize = 9;
/// Descriptions are cut past this, so one long one doesn't widen the whole card.
const MAX_DESC: u16 = 48;
/// Descriptions aren't cut shorter than this.
const MIN_DESC: u16 = 8;

/// The keys a row shows: all of them if they fit [`KEYS_MAX`] cells, else the shortest that do,
/// in their order (`right · l · C-l` reads `l · C-l`).
fn shown_keys(keys: &[String]) -> Vec<&str> {
    let width = |keys: &[&str]| {
        keys.iter().map(|key| key.width()).sum::<usize>()
            + keys.len().saturating_sub(1) * KEY_SEPARATOR.width()
    };
    let all: Vec<&str> = keys.iter().map(String::as_str).collect();
    if width(&all) <= KEYS_MAX {
        return all;
    }
    let mut by_width: Vec<usize> = (0..keys.len()).collect();
    by_width.sort_by_key(|&i| keys[i].width());
    let mut chosen = Vec::new();
    for i in by_width {
        let mut next = chosen.clone();
        next.push(i);
        next.sort_unstable();
        let next_keys: Vec<&str> = next.iter().map(|&i| all[i]).collect();
        if chosen.is_empty() || width(&next_keys) <= KEYS_MAX {
            chosen = next;
        }
    }
    chosen.into_iter().map(|i| all[i]).collect()
}

fn render_card(info: &Info, viewport: Rect, surface: &mut Surface, cx: &mut Context) {
    use helix_view::editor::CompletionIcons;

    let theme = &cx.editor.theme;
    let config = cx.editor.config();
    let card = frame::card_style(theme, theme.get("ui.popup.info"));
    let text = card.patch(theme.get("ui.text.info"));
    let keycap = frame::keycap_style(theme, card);
    let rule = frame::rule_style(theme, card);
    let accent = frame::accent_color(theme).map_or(text, |color| card.fg(color));
    let group_marker = match config.completion_menu.icons {
        CompletionIcons::NerdFont => "\u{f07b} ",
        _ => "+",
    };

    // A row's keys: in the accent colour, a dot apart.
    let keys_width = |keys: &[&str]| -> u16 {
        keys.iter().map(|key| key.width() as u16).sum::<u16>()
            + keys.len().saturating_sub(1) as u16 * KEY_SEPARATOR.width() as u16
    };
    let desc_width = |entry: &helix_view::info::InfoEntry| -> u16 {
        entry.desc.width() as u16
            + if entry.group {
                group_marker.width() as u16
            } else {
                0
            }
    };

    // The title: the keys pressed so far as key caps, then the name.
    let caps_width = |keys: &[String]| -> u16 {
        keys.iter().map(|key| key.width() as u16 + 2).sum::<u16>()
            + keys.len().saturating_sub(1) as u16 * 3
    };
    let title_width = caps_width(&info.breadcrumb)
        + if info.breadcrumb.is_empty() { 0 } else { 1 }
        + info.title.width() as u16;

    // The body: rows in columns, or the text. Rows up to half the screen, unless more columns
    // don't fit; then up to the whole room between the bufferline and the statusline.
    let chrome = 4; // the card's padding, the title and the rule under it
    let room_rows = viewport
        .height
        .saturating_sub(frame::top_inset(cx.editor) + 1 + 2 + chrome)
        .max(1);
    let room_width = viewport.width.saturating_sub(4 + 2);
    let keys: Vec<Vec<&str>> = info.entries.iter().map(|e| shown_keys(&e.keys)).collect();
    let (rows, layout) = if info.entries.is_empty() {
        (
            info.height,
            vec![Column {
                left: 0,
                keys: 0,
                width: info.width,
            }],
        )
    } else {
        let count = info.entries.len() as u16;
        let target = (viewport.height / 2)
            .saturating_sub(4)
            .max(6)
            .min(room_rows);
        // Each column as wide as its own keys and descriptions.
        let natural = |columns: u16| -> (u16, Vec<(u16, u16)>) {
            let rows = count.div_ceil(columns);
            let widths = (0..columns)
                .map(|column| {
                    let range = (column * rows) as usize..((column + 1) * rows).min(count) as usize;
                    let keys_column = keys[range.clone()]
                        .iter()
                        .map(|keys| keys_width(keys))
                        .max()
                        .unwrap_or(0);
                    let desc_column = info.entries[range]
                        .iter()
                        .map(desc_width)
                        .max()
                        .unwrap_or(0)
                        .min(MAX_DESC);
                    (keys_column, desc_column)
                })
                .collect();
            (rows, widths)
        };
        let total = |widths: &[(u16, u16)]| -> u16 {
            widths.iter().map(|(k, d)| k + KEYS_GAP + d).sum::<u16>()
                + (widths.len() as u16).saturating_sub(1) * COLUMN_GAP
        };
        let mut columns = count.div_ceil(target).max(1);
        // Fewer columns while they don't fit beside each other and the rows still fit.
        while columns > 1
            && total(&natural(columns).1) > room_width
            && count.div_ceil(columns - 1) <= room_rows
        {
            columns -= 1;
        }
        let (rows, mut widths) = natural(columns);
        // Still too wide: the longest descriptions give way first.
        while total(&widths) > room_width {
            let Some(widest) = widths
                .iter_mut()
                .filter(|(_, desc)| *desc > MIN_DESC)
                .max_by_key(|(_, desc)| *desc)
            else {
                break;
            };
            widest.1 -= 1;
        }
        let mut left = 0;
        let layout = widths
            .into_iter()
            .map(|(keys, desc)| {
                let column = Column {
                    left,
                    keys,
                    width: keys + KEYS_GAP + desc,
                };
                left += column.width + COLUMN_GAP;
                column
            })
            .collect();
        (rows, layout)
    };
    let body_width = layout.last().map_or(0, |column| column.left + column.width);

    // The card: its padding and a column of air on each side.
    let width = (body_width.max(title_width) + 4).min(viewport.width);
    let height = (rows + chrome).min(room_rows + chrome);
    let area = Rect::new(
        viewport.right().saturating_sub(width + 1),
        viewport.bottom().saturating_sub(height + 2), // the statusline and a row of air
        width,
        height,
    )
    .intersection(viewport);
    let inner =
        frame::card(surface, area, card, theme, config.popup.shadow).inner(Margin::horizontal(1));
    if inner.height < 2 {
        return;
    }

    // -- Title
    let mut x = inner.x;
    for (i, key) in info.breadcrumb.iter().enumerate() {
        if i > 0 {
            surface.set_string(x + 1, inner.y, "›", rule);
            x += 3;
        }
        x += frame::keycap(
            surface,
            x,
            inner.y,
            key,
            keycap,
            inner.right().saturating_sub(x),
        );
    }
    if !info.breadcrumb.is_empty() {
        x += 1;
    }
    surface.set_stringn(
        x,
        inner.y,
        info.title.as_ref(),
        inner.right().saturating_sub(x) as usize,
        text.add_modifier(Modifier::BOLD),
    );
    frame::rule(surface, inner.clip_top(1).with_height(1), rule);
    let body = inner.clip_top(2);

    // -- Body
    if info.entries.is_empty() {
        Paragraph::new(&Text::from(info.text.as_str()))
            .style(text)
            .render(body, surface);
        return;
    }
    let key_style = accent.add_modifier(Modifier::BOLD);
    for (i, entry) in info.entries.iter().enumerate() {
        let (column, row) = (i as u16 / rows, i as u16 % rows);
        let Some(column) = layout.get(column as usize) else {
            continue;
        };
        if row >= body.height {
            continue;
        }
        let y = body.y + row;
        let left = body.x + column.left;
        if left >= body.right() {
            continue;
        }
        let right = (left + column.width).min(body.right());
        let room = |x: u16| right.saturating_sub(x) as usize;
        let mut x = left;
        for (k, key) in keys[i].iter().enumerate() {
            if k > 0 {
                x = surface.set_stringn(x, y, KEY_SEPARATOR, room(x), rule).0;
            }
            x = surface.set_stringn(x, y, key, room(x), key_style).0;
        }
        let mut x = left + column.keys + KEYS_GAP;
        let desc_style = if entry.group {
            x = surface.set_stringn(x, y, group_marker, room(x), accent).0;
            text.add_modifier(Modifier::BOLD)
        } else {
            text
        };
        let desc = frame::fit(&entry.desc, room(x));
        surface.set_stringn(x, y, &desc, room(x), desc_style);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn keys(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| key.to_string()).collect()
    }

    #[test]
    fn a_row_shows_its_shortest_keys_when_all_dont_fit() {
        assert_eq!(vec!["w", "C-w"], shown_keys(&keys(&["w", "C-w"])));
        assert_eq!(vec!["l", "C-l"], shown_keys(&keys(&["right", "l", "C-l"])));
        assert_eq!(vec!["C-right"], shown_keys(&keys(&["C-right"])));
        assert_eq!(vec!["pageup"], shown_keys(&keys(&["pageup", "C-pageup"])));
    }
}
