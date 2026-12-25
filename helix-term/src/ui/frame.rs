//! Shared look of floating UI: the drop shadow under popups, menus, pickers and info boxes,
//! and the full-width bar with an accent that marks the selected row of menus and pickers.

use helix_view::{
    graphics::{Color, Modifier, Rect, Style},
    Theme,
};
use tui::buffer::{Buffer as Surface, Cell};

/// How much of the way to black the colors under a shadow are moved.
const SHADOW_DARKEN: f32 = 0.45;
/// The same on light colors, where a little goes a long way.
const SHADOW_DARKEN_LIGHT: f32 = 0.1;

/// How much to darken `(r, g, b)` for a shadow.
fn shadow_amount(r: u8, g: u8, b: u8) -> f32 {
    let luma = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    if luma > 140.0 {
        SHADOW_DARKEN_LIGHT
    } else {
        SHADOW_DARKEN
    }
}

/// The left-edge mark of the selected row.
pub const ACCENT: &str = "▌";

/// Draws a drop shadow one cell to the right of and below `area`, so that it seems to float
/// above what is under it. The cells keep their text but get darker: the theme's
/// `ui.popup.shadow` style if it has one, otherwise their own RGB colors darkened, otherwise
/// (16-color themes) the dim attribute. Must be drawn after the cells under the shadow.
pub fn shadow(surface: &mut Surface, area: Rect, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let custom = theme.try_get_exact("ui.popup.shadow");
    // Cells with the terminal's default background are on the theme background.
    let background = theme.get("ui.background").bg;
    let bounds = surface.area;
    let right = (area.y + 1..=area.bottom()).map(|y| (area.right(), y));
    let below = (area.x + 1..area.right()).map(|x| (x, area.bottom()));
    for (x, y) in right.chain(below) {
        if x < bounds.left() || x >= bounds.right() || y < bounds.top() || y >= bounds.bottom() {
            continue;
        }
        let cell = &mut surface[(x, y)];
        match custom {
            Some(style) => {
                cell.set_style(style);
            }
            None => darken(cell, background),
        }
    }
}

fn darken(cell: &mut Cell, background: Option<Color>) {
    let darker = |color: Color| match color {
        Color::Rgb(r, g, b) => {
            let amount = shadow_amount(r, g, b);
            let scale = |c: u8| (f32::from(c) * (1.0 - amount)).round() as u8;
            Some(Color::Rgb(scale(r), scale(g), scale(b)))
        }
        _ => None,
    };
    let bg = match cell.bg {
        Color::Reset => background.and_then(darker),
        bg => darker(bg),
    };
    match bg {
        Some(bg) => {
            cell.bg = bg;
            if let Some(fg) = darker(cell.fg) {
                cell.fg = fg;
            }
        }
        None => cell.modifier.insert(Modifier::DIM),
    }
}

/// The color of the accent mark of selected rows: the theme's `ui.menu.selected.accent`,
/// otherwise the color of the primary cursor, otherwise of keywords.
pub fn accent_color(theme: &Theme) -> Option<Color> {
    theme
        .try_get_exact("ui.menu.selected.accent")
        .and_then(|style| style.fg)
        .or_else(|| theme.get("ui.cursor.primary").bg)
        .or_else(|| theme.get("ui.cursor").bg)
        .or_else(|| theme.get("keyword").fg)
}

/// Marks `row` as the selected one: `style` across its whole width and, with `accent`, the
/// [`ACCENT`] mark in its first cell.
pub fn selection_bar(surface: &mut Surface, row: Rect, style: Style, accent: Option<Color>) {
    let row = row.intersection(surface.area);
    if row.width == 0 || row.height == 0 {
        return;
    }
    surface.set_style(row, style);
    if let Some(accent) = accent {
        let cell = &mut surface[(row.x, row.y)];
        cell.set_symbol(ACCENT);
        cell.set_fg(accent);
    }
}

thread_local! {
    static FANCY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Notes whether this frame is drawn with `editor.fancy`, for sizes worked out where the config
/// can't be reached (`Component::required_size`). Set at the start of each frame; all drawing
/// happens in it, on this thread.
pub fn set_fancy(fancy: bool) {
    FANCY.with(|cell| cell.set(fancy));
}

/// Whether this frame is drawn with `editor.fancy` (see [`set_fancy`]).
pub fn fancy() -> bool {
    FANCY.with(|cell| cell.get())
}

/// `text` cut to `width` cells, ending in an ellipsis when cut.
pub fn fit(text: &str, width: usize) -> std::borrow::Cow<'_, str> {
    use helix_core::unicode::width::{UnicodeWidthChar, UnicodeWidthStr};
    if text.width() <= width {
        return text.into();
    }
    if width == 0 {
        return "".into();
    }
    let mut cut = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        cut.push(c);
        used += w;
    }
    format!("{}…", cut.trim_end()).into()
}

/// The rows at the top of the screen that the bufferline (and its separator) takes, which
/// floating cards stay below.
pub fn top_inset(editor: &helix_view::Editor) -> u16 {
    use helix_view::editor::BufferLine;
    let config = editor.config();
    let bufferline = match config.bufferline {
        BufferLine::Always => true,
        BufferLine::Multiple => editor.documents.len() > 1,
        BufferLine::Never => false,
    };
    u16::from(bufferline) + u16::from(bufferline && config.separators.bufferline)
}

/// The look of a card (with `editor.fancy`): its background a step lighter (darker in a light
/// theme) than the editor's, unless the theme sets `ui.popup.card`, and its text. `base` is the
/// style the panel would have otherwise, such as `ui.popup` or `ui.menu`.
pub fn card_style(theme: &Theme, base: Style) -> Style {
    if let Some(style) = theme.try_get_exact("ui.popup.card") {
        return base.patch(style);
    }
    let background = theme.get("ui.background").bg;
    match (base.bg, background) {
        (Some(bg), Some(editor)) if bg != editor => base,
        (_, Some(Color::Rgb(r, g, b))) => base.bg(step(Color::Rgb(r, g, b), 0.07)),
        _ => base,
    }
}

/// `color` moved towards white by `amount`, or towards black if it is light.
pub fn step(color: Color, amount: f32) -> Color {
    match color {
        Color::Rgb(r, g, b) => {
            let light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b) > 140.0;
            let mix = |c: u8| {
                let c = f32::from(c);
                let target = if light { 0.0 } else { 255.0 };
                (c + (target - c) * amount).round() as u8
            };
            Color::Rgb(mix(r), mix(g), mix(b))
        }
        color => color,
    }
}

/// Draws a card (with `editor.fancy`): `area` filled with `style`, its top and bottom rows
/// drawn as half blocks so the card has half a row of padding above and below and its corners
/// are cut off, which softens it. Returns the area inside the padding (one cell on each side).
///
/// With `shadow`, the lower half of the bottom row and the column to the right are darkened, so
/// the card seems to float. Must be drawn after what is under it.
pub fn card(surface: &mut Surface, area: Rect, style: Style, theme: &Theme, shadow: bool) -> Rect {
    let area = area.intersection(surface.area);
    if area.width == 0 || area.height == 0 {
        return area;
    }
    let background = theme.get("ui.background").bg;
    let under_bg = |cell: &Cell| match cell.bg {
        Color::Reset => background.unwrap_or(Color::Reset),
        bg => bg,
    };
    let Some(card_bg) = style.bg.filter(|_| area.height >= 2) else {
        // Nothing to draw the edges with (or no room for them): a plain panel.
        surface.clear_with(area, style);
        return area.inner(helix_view::graphics::Margin::horizontal(1));
    };
    surface.clear_with(area.clip_top(1).clip_bottom(1), style);
    let (top, bottom) = (area.top(), area.bottom() - 1);
    for x in area.left()..area.right() {
        let first = x == area.left();
        let last = x == area.right() - 1;
        for (y, symbol) in [
            (
                top,
                if first {
                    "▗"
                } else if last {
                    "▖"
                } else {
                    "▄"
                },
            ),
            (
                bottom,
                if first {
                    "▝"
                } else if last {
                    "▘"
                } else {
                    "▀"
                },
            ),
        ] {
            let cell = &mut surface[(x, y)];
            let mut bg = under_bg(cell);
            if shadow && y == bottom && !first {
                bg = darker(bg);
            }
            cell.reset();
            cell.set_symbol(symbol);
            cell.set_fg(card_bg);
            cell.set_bg(bg);
        }
    }
    if shadow {
        let x = area.right();
        if x < surface.area.right() {
            for y in top + 1..=bottom {
                let cell = &mut surface[(x, y)];
                match theme.try_get_exact("ui.popup.shadow") {
                    Some(style) => {
                        cell.set_style(style);
                    }
                    None => darken(cell, background),
                }
            }
        }
    }
    Rect::new(
        area.x + 1,
        area.y + 1,
        area.width.saturating_sub(2),
        area.height.saturating_sub(2),
    )
}

fn darker(color: Color) -> Color {
    match color {
        Color::Rgb(r, g, b) => {
            let amount = shadow_amount(r, g, b);
            let scale = |c: u8| (f32::from(c) * (1.0 - amount)).round() as u8;
            Color::Rgb(scale(r), scale(g), scale(b))
        }
        color => color,
    }
}

/// The style of key caps (with `editor.fancy`): the theme's `ui.keycap`, otherwise bold text on
/// a background a step from the card's.
pub fn keycap_style(theme: &Theme, card: Style) -> Style {
    theme.try_get_exact("ui.keycap").unwrap_or_else(|| {
        let style = card.add_modifier(Modifier::BOLD);
        match card.bg {
            Some(bg) => style.bg(step(bg, 0.12)),
            None => style.add_modifier(Modifier::REVERSED),
        }
    })
}

/// Draws `key` as a key cap, ` key `, at `(x, y)`, at most `max` cells wide. Returns its width.
pub fn keycap(surface: &mut Surface, x: u16, y: u16, key: &str, style: Style, max: u16) -> u16 {
    use helix_core::unicode::width::UnicodeWidthStr;
    let width = (key.width() as u16 + 2).min(max);
    if width == 0 {
        return 0;
    }
    surface.set_stringn(x, y, &format!(" {key} "), width as usize, style);
    width
}

/// The style of thin rules inside cards: the theme's `ui.popup.rule`, otherwise the card's text
/// faded towards its background.
pub fn rule_style(theme: &Theme, card: Style) -> Style {
    theme
        .try_get_exact("ui.popup.rule")
        .unwrap_or_else(|| match (card.fg, card.bg) {
            (_, Some(bg @ Color::Rgb(..))) => card.fg(step(bg, 0.22)),
            _ => card.add_modifier(Modifier::DIM),
        })
}

/// Draws a thin horizontal rule across `row`.
pub fn rule(surface: &mut Surface, row: Rect, style: Style) {
    let row = row.intersection(surface.area);
    for x in row.left()..row.right() {
        let cell = &mut surface[(x, row.y)];
        cell.set_symbol("─");
        cell.set_style(style);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn shadow_darkens_the_cells_right_and_below() {
        let mut surface = Surface::empty(Rect::new(0, 0, 10, 6));
        surface.set_style(surface.area, Style::default().bg(Color::Rgb(100, 100, 100)));
        let theme = Theme::default();
        shadow(&mut surface, Rect::new(2, 1, 4, 3), &theme);

        let dark = Color::Rgb(55, 55, 55);
        // right column, from the second row down to the corner
        assert_eq!(Color::Rgb(100, 100, 100), surface[(6, 1)].bg);
        assert_eq!(dark, surface[(6, 2)].bg);
        assert_eq!(dark, surface[(6, 4)].bg);
        // the row below, from the second column
        assert_eq!(Color::Rgb(100, 100, 100), surface[(2, 4)].bg);
        assert_eq!(dark, surface[(3, 4)].bg);
        assert_eq!(dark, surface[(5, 4)].bg);
        // the popup itself and anything further away are left alone
        assert_eq!(Color::Rgb(100, 100, 100), surface[(4, 2)].bg);
        assert_eq!(Color::Rgb(100, 100, 100), surface[(7, 2)].bg);
    }

    #[test]
    fn shadow_without_rgb_colors_dims() {
        let mut surface = Surface::empty(Rect::new(0, 0, 10, 6));
        shadow(&mut surface, Rect::new(0, 0, 4, 3), &Theme::default());
        assert!(surface[(4, 1)].modifier.contains(Modifier::DIM));
    }

    #[test]
    fn shadow_is_clipped_to_the_screen() {
        let mut surface = Surface::empty(Rect::new(0, 0, 10, 6));
        // Touches the bottom right corner: nothing to draw, nothing to panic about.
        shadow(&mut surface, Rect::new(6, 3, 4, 3), &Theme::default());
    }

    #[test]
    fn selection_bar_spans_the_row() {
        let mut surface = Surface::empty(Rect::new(0, 0, 10, 3));
        let style = Style::default().bg(Color::Blue);
        selection_bar(&mut surface, Rect::new(1, 1, 8, 1), style, Some(Color::Red));
        assert_eq!(ACCENT, surface[(1, 1)].symbol.as_str());
        assert_eq!(Color::Red, surface[(1, 1)].fg);
        assert_eq!(Color::Blue, surface[(8, 1)].bg);
        assert_eq!(Color::Reset, surface[(9, 1)].bg);
        assert_eq!(Color::Reset, surface[(4, 0)].bg);
    }

    #[test]
    fn card_has_half_block_edges_and_a_padded_inside() {
        let mut surface = Surface::empty(Rect::new(0, 0, 10, 6));
        let under = Color::Rgb(10, 10, 10);
        surface.set_style(surface.area, Style::default().bg(under));
        let card_bg = Color::Rgb(40, 40, 40);
        let style = Style::default().bg(card_bg);
        let inner = card(
            &mut surface,
            Rect::new(1, 1, 6, 4),
            style,
            &Theme::default(),
            true,
        );
        assert_eq!(Rect::new(2, 2, 4, 2), inner);
        assert_eq!("▗", surface[(1, 1)].symbol.as_str());
        assert_eq!("▄", surface[(3, 1)].symbol.as_str());
        assert_eq!(card_bg, surface[(3, 1)].fg);
        assert_eq!(under, surface[(3, 1)].bg);
        assert_eq!("▘", surface[(6, 4)].symbol.as_str());
        assert_eq!(card_bg, surface[(1, 2)].bg);
        // the shadow: the lower half of the bottom row and the column to the right
        assert_eq!(Color::Rgb(6, 6, 6), surface[(3, 4)].bg);
        assert_eq!(under, surface[(1, 4)].bg);
        assert_eq!(Color::Rgb(6, 6, 6), surface[(7, 2)].bg);
        assert_eq!(under, surface[(7, 1)].bg);
        assert_eq!(under, surface[(3, 5)].bg);
    }

    #[test]
    fn card_style_steps_away_from_the_editor_background() {
        let dark = step(Color::Rgb(20, 20, 20), 0.1);
        assert_eq!(Color::Rgb(44, 44, 44), dark);
        let light = step(Color::Rgb(250, 250, 250), 0.1);
        assert_eq!(Color::Rgb(225, 225, 225), light);
    }
}
