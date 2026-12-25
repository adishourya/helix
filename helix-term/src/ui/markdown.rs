use crate::compositor::{Component, Context};
use arc_swap::ArcSwap;
use tui::{
    buffer::Buffer as Surface,
    text::{Span, Spans, Text},
};

use std::sync::Arc;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use helix_core::{
    syntax::{self, HighlightEvent, OverlayHighlights},
    RopeSlice, Syntax,
};
use helix_view::{
    graphics::{Margin, Rect, Style},
    theme::Modifier,
    Theme,
};

fn styled_multiline_text<'a>(text: &str, style: Style) -> Text<'a> {
    let spans: Vec<_> = text
        .lines()
        .map(|line| Span::styled(line.to_string(), style))
        .map(Spans::from)
        .collect();
    Text::from(spans)
}

pub fn highlighted_code_block<'a>(
    text: &str,
    language: &str,
    theme: Option<&Theme>,
    loader: &syntax::Loader,
    // Optional overlay highlights to mix in with the syntax highlights.
    //
    // Note that `OverlayHighlights` is typically used with char indexing but the only caller
    // which passes this parameter currently passes **byte indices** instead.
    additional_highlight_spans: Option<OverlayHighlights>,
) -> Text<'a> {
    let mut spans = Vec::new();
    let mut lines = Vec::new();

    let get_theme = |key: &str| -> Style { theme.map(|t| t.get(key)).unwrap_or_default() };
    let text_style = get_theme(Markdown::TEXT_STYLE);
    let code_style = get_theme(Markdown::BLOCK_STYLE);

    let theme = match theme {
        Some(t) => t,
        None => return styled_multiline_text(text, code_style),
    };

    let ropeslice = RopeSlice::from(text);
    let Some(syntax) = loader
        .language_for_match(RopeSlice::from(language))
        .and_then(|lang| Syntax::new(ropeslice, lang, loader).ok())
    else {
        return styled_multiline_text(text, code_style);
    };

    let mut syntax_highlighter = syntax.highlighter(ropeslice, loader, ..);
    let mut syntax_highlight_stack = Vec::new();
    let mut overlay_highlight_stack = Vec::new();
    let mut overlay_highlighter = syntax::OverlayHighlighter::new(additional_highlight_spans);
    let mut pos = 0;

    while pos < ropeslice.len_bytes() as u32 {
        if pos == syntax_highlighter.next_event_offset() {
            let (event, new_highlights) = syntax_highlighter.advance();
            if event == HighlightEvent::Refresh {
                syntax_highlight_stack.clear();
            }
            syntax_highlight_stack.extend(new_highlights);
        } else if pos == overlay_highlighter.next_event_offset() as u32 {
            let (event, new_highlights) = overlay_highlighter.advance();
            if event == HighlightEvent::Refresh {
                overlay_highlight_stack.clear();
            }
            overlay_highlight_stack.extend(new_highlights)
        }

        let start = pos;
        pos = syntax_highlighter
            .next_event_offset()
            .min(overlay_highlighter.next_event_offset() as u32);
        if pos == u32::MAX {
            pos = ropeslice.len_bytes() as u32;
        }
        if pos == start {
            continue;
        }
        // The highlighter should always move forward.
        // If the highlighter malfunctions, bail on syntax highlighting and log an error.
        debug_assert!(pos > start);
        if pos < start {
            log::error!("Failed to highlight '{language}': {text:?}");
            return styled_multiline_text(text, code_style);
        }

        let style = syntax_highlight_stack
            .iter()
            .chain(overlay_highlight_stack.iter())
            .fold(text_style, |acc, highlight| {
                acc.patch(theme.highlight(*highlight))
            });

        let mut slice = &text[start as usize..pos as usize];
        // TODO: do we need to handle all unicode line endings
        // here, or is just '\n' okay?
        while let Some(end) = slice.find('\n') {
            // emit span up to newline
            let text = &slice[..end];
            let text = text.replace('\t', "    "); // replace tabs
            let span = Span::styled(text, style);
            spans.push(span);

            // truncate slice to after newline
            slice = &slice[end + 1..];

            // make a new line
            let spans = std::mem::take(&mut spans);
            lines.push(Spans::from(spans));
        }

        if !slice.is_empty() {
            let span = Span::styled(slice.replace('\t', "    "), style);
            spans.push(span);
        }
    }

    if !spans.is_empty() {
        let spans = std::mem::take(&mut spans);
        lines.push(Spans::from(spans));
    }

    Text::from(lines)
}

pub struct Markdown {
    contents: String,

    config_loader: Arc<ArcSwap<syntax::Loader>>,
}

// TODO: pre-render and self reference via Pin
// better yet, just use Tendril + subtendril for references

impl Markdown {
    const TEXT_STYLE: &'static str = "ui.text";
    const BLOCK_STYLE: &'static str = "markup.raw.inline";
    const RULE_STYLE: &'static str = "punctuation.special";
    const UNNUMBERED_LIST_STYLE: &'static str = "markup.list.unnumbered";
    const NUMBERED_LIST_STYLE: &'static str = "markup.list.numbered";
    const HEADING_STYLES: [&'static str; 6] = [
        "markup.heading.1",
        "markup.heading.2",
        "markup.heading.3",
        "markup.heading.4",
        "markup.heading.5",
        "markup.heading.6",
    ];
    const INDENT: &'static str = "  ";

    pub fn new(contents: String, config_loader: Arc<ArcSwap<syntax::Loader>>) -> Self {
        Self {
            contents,
            config_loader,
        }
    }

    pub fn parse(&self, theme: Option<&Theme>) -> tui::text::Text<'_> {
        self.parse_lines(theme, false).0
    }

    /// The text, and what each of its lines is, for [`render_rich`]: tidied, with one rule
    /// where two meet, one blank line where several do, and nothing trailing.
    pub fn parse_rich(&self, theme: Option<&Theme>) -> (tui::text::Text<'_>, Vec<LineKind>) {
        self.parse_lines(theme, true)
    }

    fn parse_lines(
        &self,
        theme: Option<&Theme>,
        tidy: bool,
    ) -> (tui::text::Text<'_>, Vec<LineKind>) {
        fn push_line<'a>(spans: &mut Vec<Span<'a>>, lines: &mut Vec<Spans<'a>>) {
            let spans = std::mem::take(spans);
            if !spans.is_empty() {
                lines.push(Spans::from(spans));
            }
        }

        let mut options = Options::empty();
        options.insert(Options::ENABLE_STRIKETHROUGH);
        let parser = Parser::new_ext(&self.contents, options);

        // TODO: if possible, render links as terminal hyperlinks: https://gist.github.com/egmontkob/eb114294efbcd5adb1944c9f3cb5feda
        let mut tags = Vec::new();
        let mut spans = Vec::new();
        let mut lines = Vec::new();
        let mut list_stack = Vec::new();
        let mut kinds: Vec<LineKind> = Vec::new();

        let get_indent = |level: usize| {
            if level < 1 {
                String::new()
            } else {
                Self::INDENT.repeat(level - 1)
            }
        };

        let get_theme = |key: &str| -> Style { theme.map(|t| t.get(key)).unwrap_or_default() };
        let text_style = get_theme(Self::TEXT_STYLE);
        let code_style = get_theme(Self::BLOCK_STYLE);
        let numbered_list_style = get_theme(Self::NUMBERED_LIST_STYLE);
        let unnumbered_list_style = get_theme(Self::UNNUMBERED_LIST_STYLE);
        let rule_style = get_theme(Self::RULE_STYLE);
        let heading_styles: Vec<Style> = Self::HEADING_STYLES
            .iter()
            .map(|key| get_theme(key))
            .collect();

        // Transform text in `<code>` blocks into `Event::Code`
        let mut in_code = false;
        let parser = parser.filter_map(|event| match event {
            Event::Html(tag)
                if tag.starts_with("<code") && matches!(tag.chars().nth(5), Some(' ' | '>')) =>
            {
                in_code = true;
                None
            }
            Event::Html(tag) if *tag == *"</code>" => {
                in_code = false;
                None
            }
            Event::Text(text) if in_code => Some(Event::Code(text)),
            _ => Some(event),
        });

        for event in parser {
            match event {
                Event::Start(Tag::List(list)) => {
                    // if the list stack is not empty this is a sub list, in that
                    // case we need to push the current line before proceeding
                    if !list_stack.is_empty() {
                        push_line(&mut spans, &mut lines);
                    }

                    list_stack.push(list);
                }
                Event::End(TagEnd::List(_)) => {
                    list_stack.pop();

                    // whenever top-level list closes, empty line
                    if list_stack.is_empty() {
                        lines.push(Spans::default());
                    }
                }
                Event::Start(Tag::Item) => {
                    if list_stack.is_empty() {
                        log::warn!("markdown parsing error, list item without list");
                    }

                    tags.push(Tag::Item);

                    // get the appropriate bullet for the current list
                    let (bullet, bullet_style) = list_stack
                        .last()
                        .unwrap_or(&None) // use the '- ' bullet in case the list stack would be empty
                        .map_or((String::from("• "), unnumbered_list_style), |number| {
                            (format!("{}. ", number), numbered_list_style)
                        });

                    // increment the current list number if there is one
                    if let Some(v) = list_stack.last_mut().unwrap_or(&mut None).as_mut() {
                        *v += 1;
                    }

                    let prefix = get_indent(list_stack.len()) + bullet.as_str();
                    spans.push(Span::styled(prefix, bullet_style));
                }
                Event::Start(tag) => {
                    tags.push(tag);
                    if spans.is_empty() && !list_stack.is_empty() {
                        // TODO: could push indent + 2 or 3 spaces to align with
                        // the rest of the list.
                        spans.push(Span::from(get_indent(list_stack.len())));
                    }
                }
                Event::End(tag) => {
                    tags.pop();
                    match tag {
                        TagEnd::Heading(_)
                        | TagEnd::Paragraph
                        | TagEnd::CodeBlock
                        | TagEnd::Item => {
                            push_line(&mut spans, &mut lines);
                        }
                        _ => (),
                    }

                    // whenever heading, code block or paragraph closes, empty line
                    match tag {
                        TagEnd::Heading(level) => {
                            kinds.resize(lines.len(), LineKind::Text);
                            if let Some(kind) = kinds.last_mut() {
                                *kind = LineKind::Heading;
                            }
                            lines.push(Spans::default());
                            // Under the big headings, a rule.
                            let big = matches!(level, HeadingLevel::H1 | HeadingLevel::H2);
                            kinds.push(if big { LineKind::Rule } else { LineKind::Text });
                        }
                        TagEnd::CodeBlock => {
                            lines.push(Spans::default());
                            // After a leading code block (a signature), a rule.
                            let leading = kinds.iter().all(|kind| *kind == LineKind::Code);
                            kinds.resize(lines.len() - 1, LineKind::Text);
                            kinds.push(if leading {
                                LineKind::Rule
                            } else {
                                LineKind::Text
                            });
                        }
                        TagEnd::Paragraph => {
                            lines.push(Spans::default());
                        }
                        _ => (),
                    }
                }
                Event::Text(text) => {
                    if let Some(Tag::CodeBlock(kind)) = tags.last() {
                        let language = match kind {
                            CodeBlockKind::Fenced(language) => language,
                            CodeBlockKind::Indented => "",
                        };
                        let tui_text = highlighted_code_block(
                            &text,
                            language,
                            theme,
                            &self.config_loader.load(),
                            None,
                        );
                        kinds.resize(lines.len(), LineKind::Text);
                        lines.extend(tui_text.lines);
                        kinds.resize(lines.len(), LineKind::Code);
                    } else {
                        let style = match tags.last() {
                            Some(Tag::Heading { level, .. }) => match level {
                                HeadingLevel::H1 => heading_styles[0],
                                HeadingLevel::H2 => heading_styles[1],
                                HeadingLevel::H3 => heading_styles[2],
                                HeadingLevel::H4 => heading_styles[3],
                                HeadingLevel::H5 => heading_styles[4],
                                HeadingLevel::H6 => heading_styles[5],
                            },
                            Some(Tag::Emphasis) => text_style.add_modifier(Modifier::ITALIC),
                            Some(Tag::Strong) => text_style.add_modifier(Modifier::BOLD),
                            Some(Tag::Strikethrough) => {
                                text_style.add_modifier(Modifier::CROSSED_OUT)
                            }
                            _ => text_style,
                        };
                        spans.push(Span::styled(text, style));
                    }
                }
                Event::Code(text) | Event::Html(text) => {
                    spans.push(Span::styled(text, code_style));
                }
                Event::SoftBreak | Event::HardBreak => {
                    push_line(&mut spans, &mut lines);
                    if !list_stack.is_empty() {
                        // TODO: could push indent + 2 or 3 spaces to align with
                        // the rest of the list.
                        spans.push(Span::from(get_indent(list_stack.len())));
                    }
                }
                Event::Rule => {
                    kinds.resize(lines.len(), LineKind::Text);
                    lines.push(Spans::from(Span::styled("───", rule_style)));
                    kinds.push(LineKind::Rule);
                    lines.push(Spans::default());
                }
                // TaskListMarker(bool) true if checked
                _ => {
                    log::warn!("unhandled markdown event {:?}", event);
                }
            }
            // build up a vec of Paragraph tui widgets
            kinds.resize(lines.len(), LineKind::Text);
        }

        if !spans.is_empty() {
            lines.push(Spans::from(spans));
        }

        // if last line is empty, remove it
        if let Some(line) = lines.last() {
            if line.0.is_empty() {
                lines.pop();
            }
        }
        kinds.resize(lines.len(), LineKind::Text);
        if !tidy {
            return (Text::from(lines), kinds);
        }

        // One rule where two meet (with only blank lines between), and none at the end.
        let is_blank = |line: &Spans| line.0.iter().all(|span| span.content.trim().is_empty());
        // Also one blank line where several meet.
        let mut last_seen = None;
        let mut last_blank = false;
        let mut keep = Vec::with_capacity(lines.len());
        for (line, kind) in lines.into_iter().zip(kinds) {
            let blank = is_blank(&line) && kind == LineKind::Text;
            if blank {
                if !last_blank {
                    keep.push((line, kind));
                }
                last_blank = true;
                continue;
            }
            if kind == LineKind::Rule && last_seen == Some(LineKind::Rule) {
                continue;
            }
            last_blank = false;
            last_seen = Some(kind);
            keep.push((line, kind));
        }
        // A rule separates well enough on its own: no blank line beside it.
        let rule_at = |keep: &[(Spans, LineKind)], i: usize| {
            keep.get(i).is_some_and(|(_, kind)| *kind == LineKind::Rule)
        };
        let keep: Vec<_> = (0..keep.len())
            .filter(|&i| {
                let (line, kind) = &keep[i];
                !(*kind == LineKind::Text
                    && is_blank(line)
                    && (rule_at(&keep, i + 1) || (i > 0 && rule_at(&keep, i - 1))))
            })
            .map(|i| keep[i].clone())
            .collect();
        let (mut lines, mut kinds): (Vec<_>, Vec<_>) = keep.into_iter().unzip();
        while kinds.last().is_some_and(|kind| *kind == LineKind::Rule)
            || lines.last().is_some_and(is_blank)
        {
            lines.pop();
            kinds.pop();
        }

        (Text::from(lines), kinds)
    }
}

/// What a line of rendered markdown is, for [`render_rich`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Text,
    Heading,
    /// A line of a code block.
    Code,
    /// A horizontal rule: `---`, under a big heading, or after a leading code block.
    Rule,
}

/// Draws rendered markdown the rich way (`editor.fancy`), wrapped to `area` and scrolled by
/// `scroll` rows: code blocks on a tinted band that reaches into the margin on each side,
/// rules as thin lines across, headings in bold. `card` is the style of what it is drawn on.
pub fn render_rich(
    text: &Text,
    kinds: &[LineKind],
    area: Rect,
    scroll: u16,
    surface: &mut Surface,
    theme: &Theme,
    card: Style,
) {
    use tui::widgets::{Paragraph, Widget, Wrap};

    let tint = code_tint(theme, card);
    let rule = super::frame::rule_style(theme, card);
    let mut row: i32 = -i32::from(scroll);
    for (line, kind) in text.lines.iter().zip(kinds.iter().copied()) {
        let mut line = line.clone();
        if kind == LineKind::Heading {
            for span in &mut line.0 {
                span.style = span.style.add_modifier(Modifier::BOLD);
            }
        }
        let line = Text::from(line);
        let height = i32::from(crate::ui::text::required_size(&line, area.width).1.max(1));
        let (top, bottom) = (row, row + height);
        row = bottom;
        if bottom <= 0 {
            continue;
        }
        if top >= i32::from(area.height) {
            break;
        }
        let first = top.max(0) as u16;
        let last = bottom.min(i32::from(area.height)) as u16;
        let rect = Rect::new(area.x, area.y + first, area.width, last - first);
        match kind {
            LineKind::Rule => {
                super::frame::rule(surface, rect.with_height(1), rule);
                continue;
            }
            LineKind::Code => {
                if let Some(tint) = tint {
                    // Into the margin on both sides, as a band.
                    let band = Rect::new(
                        rect.x.saturating_sub(1),
                        rect.y,
                        rect.width + 2,
                        rect.height,
                    )
                    .intersection(surface.area);
                    surface.set_style(band, Style::default().bg(tint));
                }
            }
            _ => (),
        }
        Paragraph::new(&line)
            .wrap(Wrap { trim: false })
            .scroll(((-top).max(0) as u16, 0))
            .render(rect, surface);
    }
}

/// The background of code blocks: the theme's `markup.raw.block`, otherwise a step darker than
/// the card.
fn code_tint(theme: &Theme, card: Style) -> Option<helix_view::theme::Color> {
    use helix_view::theme::Color;
    if let Some(bg) = theme
        .try_get_exact("markup.raw.block")
        .and_then(|style| style.bg)
    {
        return Some(bg);
    }
    match card.bg? {
        Color::Rgb(r, g, b) => {
            let light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b) > 140.0;
            let keep = if light { 0.94 } else { 0.72 };
            let scale = |c: u8| (f32::from(c) * keep).round() as u8;
            Some(Color::Rgb(scale(r), scale(g), scale(b)))
        }
        _ => None,
    }
}

impl Component for Markdown {
    fn render(&mut self, area: Rect, surface: &mut Surface, cx: &mut Context) {
        use tui::widgets::{Paragraph, Widget, Wrap};

        if cx.editor.config().fancy {
            let (text, kinds) = self.parse_rich(Some(&cx.editor.theme));
            let card = super::frame::card_style(&cx.editor.theme, cx.editor.theme.get("ui.popup"));
            render_rich(
                &text,
                &kinds,
                area.inner(Margin::all(1)),
                cx.scroll.unwrap_or_default() as u16,
                surface,
                &cx.editor.theme,
                card,
            );
            return;
        }
        let text = self.parse(Some(&cx.editor.theme));

        let par = Paragraph::new(&text)
            .wrap(Wrap { trim: false })
            .scroll((cx.scroll.unwrap_or_default() as u16, 0));

        let margin = Margin::all(1);
        par.render(area.inner(margin), surface);
    }

    fn required_size(&mut self, viewport: (u16, u16)) -> Option<(u16, u16)> {
        let padding = 2;
        let contents = if super::frame::fancy() {
            self.parse_rich(None).0
        } else {
            self.parse(None)
        };

        // TODO: account for tab width
        let max_text_width = (viewport.0.saturating_sub(padding)).min(120);
        let (width, height) = crate::ui::text::required_size(&contents, max_text_width);

        Some((width + padding, height + padding))
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn markdown(text: &str) -> Markdown {
        Markdown::new(
            text.to_string(),
            Arc::new(ArcSwap::from_pointee(syntax::Loader::default())),
        )
    }

    #[test]
    fn rich_lines_know_what_they_are() {
        let md = markdown("```\nfn area() -> f64\n```\n---\nThe area.\n\n# Example\n\nMore.");
        let (text, kinds) = md.parse_rich(None);
        let lines: Vec<String> = text
            .lines
            .iter()
            .map(|line| line.0.iter().map(|span| span.content.as_ref()).collect())
            .collect();
        let pairs: Vec<_> = lines.iter().map(String::as_str).zip(kinds).collect();
        assert_eq!(
            vec![
                ("fn area() -> f64", LineKind::Code),
                // after a leading code block a rule; the `---` after it is the same rule
                ("", LineKind::Rule),
                ("The area.", LineKind::Text),
                ("", LineKind::Text),
                ("Example", LineKind::Heading),
                ("", LineKind::Rule),
                ("More.", LineKind::Text),
            ],
            pairs
        );
    }

    #[test]
    fn nothing_trails_the_last_line() {
        let md = markdown("```\nfn area() -> f64\n```\n---\n");
        let (text, kinds) = md.parse_rich(None);
        assert_eq!(1, text.lines.len());
        assert_eq!(vec![LineKind::Code], kinds);
    }

    #[test]
    fn code_blocks_are_drawn_on_a_band_into_the_margin() {
        let md = markdown("```\nlet a = 1;\n```\ntext");
        let (text, kinds) = md.parse_rich(None);
        let mut surface = Surface::empty(Rect::new(0, 0, 20, 5));
        let card = Style::default().bg(helix_view::theme::Color::Rgb(40, 40, 40));
        surface.set_style(surface.area, card);
        render_rich(
            &text,
            &kinds,
            Rect::new(1, 1, 18, 3),
            0,
            &mut surface,
            &Theme::default(),
            card,
        );
        let band = helix_view::theme::Color::Rgb(29, 29, 29);
        // the code line, from margin to margin
        assert_eq!(band, surface[(0, 1)].bg);
        assert_eq!(band, surface[(19, 1)].bg);
        assert_eq!("l", surface[(1, 1)].symbol.as_str());
        // the rest is on the card
        assert_eq!(card.bg.unwrap(), surface[(5, 2)].bg);
    }
}
