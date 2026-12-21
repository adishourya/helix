//! Turns nbformat outputs into lines of text to show below their cell.

use serde_json::Value;

use super::latex::LatexStyle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    /// stdout and results.
    Text,
    /// stderr.
    Stderr,
    /// An exception's traceback.
    Error,
}

/// One output, as the lines to draw or an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: OutputKind,
    pub lines: Vec<String>,
    pub image: Option<Image>,
}

impl Block {
    fn text(kind: OutputKind, lines: Vec<String>) -> Self {
        Self {
            kind,
            lines,
            image: None,
        }
    }

    pub fn height(&self) -> usize {
        match &self.image {
            Some(image) => image.rows as usize,
            None => self.lines.len(),
        }
    }
}

/// The one line shown in place of the folded outputs `blocks`.
pub fn folded(blocks: &[Block]) -> Block {
    let rows: usize = blocks.iter().map(Block::height).sum();
    let images = blocks.iter().filter(|block| block.image.is_some()).count();
    let what = match (rows, images) {
        (_, 0) => format!("{rows} line{}", if rows == 1 { "" } else { "s" }),
        (_, 1) if blocks.len() == 1 => "an image".to_string(),
        _ => format!("{} outputs", blocks.len()),
    };
    let kind = if blocks.iter().any(|block| block.kind == OutputKind::Error) {
        OutputKind::Error
    } else {
        OutputKind::Text
    };
    Block::text(kind, vec![format!("⋯ {what} of output folded")])
}

/// A PNG to show in `cols` × `rows` cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub png_base64: std::sync::Arc<str>,
    pub cols: u16,
    pub rows: u16,
}

/// How images are laid out: the terminal's cell size in pixels and the maximum size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLayout {
    pub cell_size: (u16, u16),
    pub max_cols: u16,
    pub max_rows: u16,
}

/// What [`blocks`] depend on besides the outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutOptions {
    pub max_lines: usize,
    /// `None` shows images as their text fallback.
    pub images: Option<ImageLayout>,
    /// How `text/latex` outputs are rendered as images, `None` to show their text fallback.
    pub latex: Option<super::latex::LatexStyle>,
    /// [`super::latex::generation`], so layouts are redone when formulas are rendered.
    pub latex_generation: u64,
}

/// The PNG of a result or display output, or of its rendered LaTeX, shown as an image if
/// possible.
fn output_image(output: &Value, layout: ImageLayout, latex: Option<LatexStyle>) -> Option<Image> {
    let data = output.get("data")?;
    let png: std::sync::Arc<str> = match data.get("image/png") {
        Some(png) => multiline(png).into(),
        None => super::latex::lookup(&multiline(data.get("text/latex")?), latex?)?,
    };
    let size = crate::images::png_size(&png)?;
    let (cols, rows) =
        crate::images::fit(size, layout.cell_size, (layout.max_cols, layout.max_rows));
    Some(Image {
        png_base64: png,
        cols,
        rows,
    })
}

/// nbformat stores multiline strings either as a string or as a list of lines.
pub(super) fn multiline(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(lines) => lines.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

/// Removes ANSI escape sequences (tracebacks are colored), resolves carriage returns the way a
/// terminal would (progress bars) and expands tabs.
pub fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI: parameters up to a final byte in `@`..=`~`.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ST.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => out.push_str("    "),
            c => out.push(c),
        }
    }
    out.split('\n')
        .map(|line| match line.trim_end_matches('\r').rsplit_once('\r') {
            Some((_, last)) => last,
            None => line.trim_end_matches('\r'),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn text_lines(text: &str) -> Vec<String> {
    let text = clean_text(text);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n').map(str::to_string).collect()
}

/// The text of an output, or `None` for outputs that show nothing.
fn output_text(output: &Value) -> Option<(OutputKind, Vec<String>)> {
    let output_type = output.get("output_type").and_then(Value::as_str)?;
    match output_type {
        "stream" => {
            let kind = if output.get("name").and_then(Value::as_str) == Some("stderr") {
                OutputKind::Stderr
            } else {
                OutputKind::Text
            };
            Some((kind, text_lines(&multiline(output.get("text")?))))
        }
        "execute_result" | "display_data" => {
            let data = output.get("data")?.as_object()?;
            let lines = match data.get("text/plain") {
                Some(text) => text_lines(&multiline(text)),
                None => {
                    let mime = data.keys().next()?;
                    vec![format!("[{mime}]")]
                }
            };
            Some((OutputKind::Text, lines))
        }
        "error" => {
            let traceback: Vec<String> = output
                .get("traceback")
                .and_then(Value::as_array)
                .map(|lines| {
                    lines
                        .iter()
                        .filter_map(Value::as_str)
                        .flat_map(text_lines)
                        .collect()
                })
                .unwrap_or_default();
            let lines = if traceback.is_empty() {
                let field = |name| output.get(name).and_then(Value::as_str).unwrap_or("");
                vec![format!("{}: {}", field("ename"), field("evalue"))]
            } else {
                traceback
            };
            Some((OutputKind::Error, lines))
        }
        _ => Some((OutputKind::Text, vec![format!("[{output_type}]")])),
    }
}

/// The blocks to draw for `outputs`. Text is at most `max_lines` high: tracebacks keep their
/// last lines, where the exception is; other outputs keep their first lines.
pub fn blocks(outputs: &[Value], options: LayoutOptions) -> Vec<Block> {
    let max_lines = options.max_lines.max(2);
    outputs
        .iter()
        .filter_map(|output| {
            if let Some(image) = options
                .images
                .and_then(|layout| output_image(output, layout, options.latex))
            {
                return Some(Block {
                    kind: OutputKind::Text,
                    lines: Vec::new(),
                    image: Some(image),
                });
            }
            let (kind, lines) = output_text(output)?;
            Some(Block::text(kind, lines))
        })
        .filter(|block| block.image.is_some() || !block.lines.is_empty())
        .map(|mut block| {
            let Block { kind, lines, .. } = &mut block;
            if lines.len() > max_lines {
                let hidden = lines.len() - (max_lines - 1);
                if *kind == OutputKind::Error {
                    lines.drain(..hidden);
                    lines.insert(0, format!("… {hidden} more lines"));
                } else {
                    lines.truncate(max_lines - 1);
                    lines.push(format!("… {hidden} more lines"));
                }
            }
            block
        })
        .collect()
}

/// Where a cell's outputs go and what they show.
#[derive(Debug, Clone)]
pub struct Placement {
    /// Document line the outputs are shown below.
    pub line: usize,
    /// Char index of the end of that line, where the outputs are anchored.
    pub anchor: usize,
    /// Whether the cell changed since the outputs were produced.
    pub stale: bool,
    pub blocks: Vec<Block>,
}

impl Placement {
    pub fn height(&self) -> usize {
        self.blocks.iter().map(Block::height).sum()
    }
}

/// Reserves the rows below each cell for its outputs.
pub struct OutputAnnotations {
    placements: std::sync::Arc<Vec<Placement>>,
    /// Index of the next placement whose anchor will be reached.
    next: usize,
    /// Rows to reserve at the end of the current line.
    pending: usize,
}

impl OutputAnnotations {
    pub fn new(placements: std::sync::Arc<Vec<Placement>>) -> Self {
        Self {
            placements,
            next: 0,
            pending: 0,
        }
    }

    fn next_anchor(&self) -> usize {
        self.placements
            .get(self.next)
            .map_or(usize::MAX, |placement| placement.anchor)
    }
}

impl helix_core::text_annotations::LineAnnotation for OutputAnnotations {
    fn reset_pos(&mut self, char_idx: usize) -> usize {
        self.next = self
            .placements
            .partition_point(|placement| placement.anchor < char_idx);
        self.pending = 0;
        self.next_anchor()
    }

    /// Text hidden by a fold keeps its cells' outputs: they go below the fold's line, after
    /// each other (see `CellOutputs` in helix-term).
    fn skip_concealed_anchors(&mut self, conceal_end_char_idx: usize) -> usize {
        while let Some(placement) = self.placements.get(self.next) {
            if placement.anchor >= conceal_end_char_idx {
                break;
            }
            self.pending += placement.height();
            self.next += 1;
        }
        self.next_anchor()
    }

    fn process_anchor(
        &mut self,
        _grapheme: &helix_core::doc_formatter::FormattedGrapheme,
    ) -> usize {
        if let Some(placement) = self.placements.get(self.next) {
            self.pending += placement.height();
            self.next += 1;
        }
        self.next_anchor()
    }

    fn insert_virtual_lines(
        &mut self,
        _line_end_char_idx: usize,
        _line_end_visual_pos: helix_core::Position,
        _doc_line: usize,
    ) -> helix_core::Position {
        helix_core::Position::new(std::mem::take(&mut self.pending), 0)
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use serde_json::json;

    fn text_only(max_lines: usize) -> LayoutOptions {
        LayoutOptions {
            max_lines,
            images: None,
            latex: None,
            latex_generation: 0,
        }
    }

    #[test]
    fn images() {
        // 2×3 px, as in the sample notebook.
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAADCAYAAAC56t6BAAAAEUlEQVR4nGP8z8Dwn4EBCwAAKAQB/VIqZQAAAABJRU5ErkJggg==";
        let output = json!({
            "output_type": "display_data",
            "data": {"image/png": png, "text/plain": "<Figure>"},
        });
        let layout = ImageLayout {
            cell_size: (1, 1),
            max_cols: 80,
            max_rows: 20,
        };
        let options = LayoutOptions {
            max_lines: 20,
            images: Some(layout),
            latex: None,
            latex_generation: 0,
        };
        let blocks = blocks(std::slice::from_ref(&output), options);
        let image = blocks[0].image.as_ref().unwrap();
        assert_eq!((2, 3), (image.cols, image.rows));
        assert_eq!(3, blocks[0].height());
        assert_eq!(png, &*image.png_base64);

        // Without images (or with a broken PNG) the text is shown.
        let blocks = super::blocks(&[output], text_only(20));
        assert_eq!(vec!["<Figure>".to_string()], blocks[0].lines);
        let broken = json!({
            "output_type": "display_data",
            "data": {"image/png": "bm90IGEgcG5n", "text/plain": "<Figure>"},
        });
        assert_eq!(None, super::blocks(&[broken], options)[0].image);
    }

    #[test]
    fn latex() {
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAADCAYAAAC56t6BAAAAEUlEQVR4nGP8z8Dwn4EBCwAAKAQB/VIqZQAAAABJRU5ErkJggg==";
        let tex = "$\\displaystyle x^{2}$ (output.rs test)";
        let output = json!({
            "output_type": "execute_result",
            "data": {"text/latex": [tex], "text/plain": ["x**2"]},
        });
        let style = LatexStyle {
            fg: (1, 2, 3),
            ppi: 100,
            cell: (1, 1),
        };
        let mut options = LayoutOptions {
            max_lines: 20,
            images: Some(ImageLayout {
                cell_size: (1, 1),
                max_cols: 80,
                max_rows: 20,
            }),
            latex: None,
            latex_generation: 0,
        };
        // Without LaTeX rendering the text fallback is shown.
        let blocks = blocks(std::slice::from_ref(&output), options);
        assert_eq!(None, blocks[0].image);
        assert_eq!(vec!["x**2".to_string()], blocks[0].lines);

        // Once rendered, the image.
        super::super::latex::insert(tex, style, png);
        options.latex = Some(style);
        let blocks = super::blocks(&[output], options);
        let image = blocks[0].image.as_ref().unwrap();
        assert_eq!((2, 3), (image.cols, image.rows));
        assert_eq!(png, &*image.png_base64);
    }

    #[test]
    fn cleans_text() {
        assert_eq!(
            "ZeroDivisionError: division by zero",
            clean_text("\x1b[0;31mZeroDivisionError\x1b[0m: division by zero")
        );
        assert_eq!("100%", clean_text("10%\r50%\r100%"));
        assert_eq!("a\nb", clean_text("a\r\nb"));
        assert_eq!("    x", clean_text("\tx"));
        assert_eq!("link", clean_text("\x1b]8;;http://x\x1b\\link\x1b]8;;\x07"));
    }

    #[test]
    fn output_blocks() {
        let outputs = [
            json!({"output_type": "stream", "name": "stdout", "text": ["hi\n", "there\n"]}),
            json!({"output_type": "stream", "name": "stderr", "text": "warn\n"}),
            json!({"output_type": "execute_result", "data": {"text/plain": ["array([0, 1, 2])"]}}),
            json!({"output_type": "display_data", "data": {"text/html": "<b>x</b>"}}),
            json!({"output_type": "error", "ename": "E", "evalue": "v", "traceback": ["\x1b[31mline1\x1b[0m\nline2", "E: v"]}),
            json!({"output_type": "stream", "name": "stdout", "text": ""}),
        ];
        let blocks = blocks(&outputs, text_only(20));
        assert_eq!(
            vec![
                Block::text(OutputKind::Text, vec!["hi".into(), "there".into()]),
                Block::text(OutputKind::Stderr, vec!["warn".into()]),
                Block::text(OutputKind::Text, vec!["array([0, 1, 2])".into()]),
                Block::text(OutputKind::Text, vec!["[text/html]".into()]),
                Block::text(
                    OutputKind::Error,
                    vec!["line1".into(), "line2".into(), "E: v".into()]
                ),
            ],
            blocks
        );
    }

    #[test]
    fn long_outputs_are_cut() {
        let text: String = (1..=10).map(|i| format!("{i}\n")).collect();
        let stream = json!({"output_type": "stream", "name": "stdout", "text": text});
        let lines = &blocks(&[stream], text_only(4))[0].lines;
        assert_eq!(&vec!["1", "2", "3", "… 7 more lines"], lines);

        let traceback: Vec<String> = (1..=10).map(|i| i.to_string()).collect();
        let error = json!({"output_type": "error", "traceback": traceback});
        let lines = &blocks(&[error], text_only(4))[0].lines;
        assert_eq!(&vec!["… 7 more lines", "8", "9", "10"], lines);
    }
}
