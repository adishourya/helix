//! Shared look of floating UI: the drop shadow under popups, menus, pickers and info boxes,
//! and the full-width bar with an accent that marks the selected row of menus and pickers.

use helix_view::{
    graphics::{Color, Modifier, Rect, Style},
    Theme,
};
use tui::buffer::{Buffer as Surface, Cell};

/// How much of the way to black the colors under a shadow are moved.
const SHADOW_DARKEN: f32 = 0.45;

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
            let scale = |c: u8| (f32::from(c) * (1.0 - SHADOW_DARKEN)).round() as u8;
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
}
