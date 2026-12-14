//! Shaded backgrounds for whole rows: full-line comments, and (see [`super::CellOutputs`])
//! notebook outputs, so they stand apart from code.

use helix_core::RopeSlice;
use helix_view::editor::NotebookConfig;
use helix_view::graphics::{Color, Modifier, Rect};
use helix_view::theme::Style;
use helix_view::{Document, Theme};

use crate::ui::document::{LinePos, TextRenderer};
use crate::ui::text_decorations::Decoration;

/// How far the default comment row background is moved from the background towards the text
/// color.
pub const COMMENT_SHADE: f32 = 0.05;
/// The same for notebook output rows, a little stronger than comments.
pub const OUTPUT_SHADE: f32 = 0.09;

/// The style of a row kind: the theme's `scope` if it sets it, otherwise a background `amount`
/// of the way from `ui.background` to `ui.text`. `None` if the theme sets neither scope nor
/// RGB background to derive one from (e.g. themes using the terminal's background).
pub fn row_style(theme: &Theme, scope: &str, amount: f32) -> Option<Style> {
    if let Some(style) = theme.try_get_exact(scope) {
        return Some(style);
    }
    let Color::Rgb(r, g, b) = theme.get("ui.background").bg? else {
        return None;
    };
    let target = match theme.get("ui.text").fg {
        Some(Color::Rgb(r, g, b)) => (r, g, b),
        // Lighter on dark backgrounds, darker on light ones.
        _ if u32::from(r) + u32::from(g) + u32::from(b) < 3 * 128 => (255, 255, 255),
        _ => (0, 0, 0),
    };
    let mix = |from: u8, to: u8| {
        (f32::from(from) + (f32::from(to) - f32::from(from)) * amount).round() as u8
    };
    Some(Style::default().bg(Color::Rgb(
        mix(r, target.0),
        mix(g, target.1),
        mix(b, target.2),
    )))
}

/// A foreground `amount` of the way from `ui.text` to `ui.background`, for dimmed text. Falls
/// back to the terminal's dim attribute when the theme has no RGB colors to mix.
pub fn mixed_fg(theme: &Theme, amount: f32) -> Style {
    let (Some(Color::Rgb(r, g, b)), Some(Color::Rgb(br, bg, bb))) =
        (theme.get("ui.text").fg, theme.get("ui.background").bg)
    else {
        return Style::default().add_modifier(Modifier::DIM);
    };
    let mix = |from: u8, to: u8| {
        (f32::from(from) + (f32::from(to) - f32::from(from)) * amount).round() as u8
    };
    Style::default().fg(Color::Rgb(mix(r, br), mix(g, bg), mix(b, bb)))
}

/// The style of notebook output rows: `ui.notebook.output.background`, whose foreground (if
/// set) colors output text, or a shade of the background. `None` when
/// `notebook.shade-outputs` is off.
pub fn output_row_style(theme: &Theme, config: &NotebookConfig) -> Option<Style> {
    if !config.shade_outputs {
        return None;
    }
    row_style(theme, "ui.notebook.output.background", OUTPUT_SHADE)
}

/// Shades the rows of lines that are only a comment (after indentation), in any language
/// with line comments.
pub struct CommentRows<'a> {
    text: RopeSlice<'a>,
    tokens: &'a [String],
    style: Style,
}

impl<'a> CommentRows<'a> {
    pub fn new(doc: &'a Document, theme: &Theme) -> Option<Self> {
        let tokens = doc.language_config()?.comment_tokens.as_deref()?;
        if tokens.is_empty() {
            return None;
        }
        let style = row_style(theme, "ui.background.comment", COMMENT_SHADE)?;
        Some(Self {
            text: doc.text().slice(..),
            tokens,
            style,
        })
    }
}

/// Whether `line` is a comment: starts with one of `tokens` after whitespace.
pub fn is_comment_line(line: RopeSlice, tokens: &[String]) -> bool {
    let rest = || line.chars().skip_while(|c| *c == ' ' || *c == '\t');
    tokens
        .iter()
        .filter(|token| !token.is_empty())
        .any(|token| rest().take(token.chars().count()).eq(token.chars()))
}

impl Decoration for CommentRows<'_> {
    fn decorate_line(&mut self, renderer: &mut TextRenderer, pos: LinePos) {
        if pos.doc_line >= self.text.len_lines()
            || !is_comment_line(self.text.line(pos.doc_line), self.tokens)
        {
            return;
        }
        let viewport = renderer.viewport;
        renderer.set_style(
            Rect::new(viewport.x, pos.visual_line, viewport.width, 1),
            self.style,
        );
    }
}

#[cfg(test)]
mod test {
    use super::{is_comment_line, output_row_style, row_style};
    use helix_core::Rope;
    use helix_view::editor::NotebookConfig;
    use helix_view::graphics::Color;
    use helix_view::Theme;

    fn theme(toml: &str) -> Theme {
        Theme::from(toml::from_str::<toml::Value>(toml).unwrap())
    }

    #[test]
    fn row_styles() {
        // The theme's scope wins.
        let set = theme(
            r##"
            "ui.background" = { bg = "#000000" }
            "ui.background.comment" = { bg = "#123456" }
            "##,
        );
        let style = row_style(&set, "ui.background.comment", 0.5).unwrap();
        assert_eq!(Some(Color::Rgb(0x12, 0x34, 0x56)), style.bg);

        // Otherwise the background moved towards the text color...
        let derived = theme(
            r##"
            "ui.background" = { bg = "#000000" }
            "ui.text" = "#c8640a"
            "##,
        );
        let style = row_style(&derived, "ui.background.comment", 0.5).unwrap();
        assert_eq!(Some(Color::Rgb(100, 50, 5)), style.bg);

        // ...or towards black or white without an RGB text color.
        let light = theme(r##""ui.background" = { bg = "#ffffff" }"##);
        let style = row_style(&light, "ui.background.comment", 0.1).unwrap();
        assert_eq!(Some(Color::Rgb(230, 230, 230)), style.bg);

        // Nothing to derive from: the terminal's background.
        assert_eq!(None, row_style(&theme(""), "ui.background.comment", 0.1));
    }

    #[test]
    fn output_shading_can_be_turned_off() {
        let theme = theme(r##""ui.notebook.output.background" = { bg = "#123456" }"##);
        let mut config = NotebookConfig::default();
        assert!(output_row_style(&theme, &config).is_some());
        config.shade_outputs = false;
        assert_eq!(None, output_row_style(&theme, &config));

        let config: NotebookConfig = toml::from_str("shade-outputs = false").unwrap();
        assert!(!config.shade_outputs);
    }

    #[test]
    fn comment_lines() {
        let tokens = ["//".to_string(), "#".to_string()];
        let check = |text: &str| is_comment_line(Rope::from(text).slice(..), &tokens);
        assert!(check("# a comment\n"));
        assert!(check("    # indented\n"));
        assert!(check("\t// tab\n"));
        assert!(check("/// doc comment"));
        assert!(check("#"));
        assert!(check("# %% cell marker"));
        assert!(!check("x = 1  # trailing\n"));
        assert!(!check("/ not a comment"));
        assert!(!check("/"));
        assert!(!check("\n"));
        assert!(!check(""));
    }
}
