use crate::handlers::completion::LspCompletionItem;
use crate::ui::{menu, Markdown, Menu, Popup, PromptEvent};
use crate::{
    compositor::{Component, Context, Event, EventResult},
    handlers::completion::{
        trigger_auto_completion, CompletionItem, CompletionResponse, ResolveHandler,
    },
};
use helix_core::snippets::{ActiveSnippet, RenderedSnippet, Snippet};
use helix_core::{self as core, chars, fuzzy::MATCHER, Assoc, Change, Transaction};
use helix_lsp::{lsp, util, OffsetEncoding};
use helix_view::{
    editor::CompleteAction,
    handlers::lsp::SignatureHelpInvoked,
    theme::{Color, Modifier, Style},
    ViewId,
};
use helix_view::{graphics::Rect, Document, Editor};
use nucleo::{
    pattern::{Atom, AtomKind, CaseMatching, Normalization},
    Config, Utf32Str,
};
use tui::text::Spans;
use tui::{buffer::Buffer as Surface, text::Span};

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashMap;

use helix_core::unicode::width::{UnicodeWidthChar, UnicodeWidthStr};
use helix_view::editor::{CompletionIcons, CompletionKeys};

/// What completion rows need besides the item: set up once from the config and theme, with
/// the filter updated as the user types.
pub struct CompletionRowData {
    dir_style: Style,
    filter: String,
    icons: CompletionIcons,
    detail: bool,
    match_style: Style,
    detail_style: Style,
    kind_styles: HashMap<&'static str, Style>,
}

impl CompletionRowData {
    fn new(editor: &Editor) -> Self {
        let theme = &editor.theme;
        let config = editor.config();
        let kind_styles = KINDS
            .iter()
            .map(|kind| {
                let style = theme
                    .try_get_exact(&format!("ui.menu.kind.{}", kind.name))
                    .or_else(|| kind.scope.and_then(|scope| theme.try_get(scope)))
                    .unwrap_or_default();
                // Only the color: the row's own background shows through.
                (
                    kind.name,
                    Style::default().fg(style.fg.unwrap_or(Color::Reset)),
                )
            })
            .collect();
        Self {
            dir_style: theme.get("ui.text.directory"),
            filter: String::new(),
            icons: config.completion_menu.icons,
            detail: config.completion_menu.detail,
            match_style: theme.try_get_exact("ui.menu.match").unwrap_or_else(|| {
                Style::default()
                    .fg(theme.get("special").fg.unwrap_or(Color::Reset))
                    .add_modifier(Modifier::BOLD)
            }),
            detail_style: theme
                .try_get_exact("ui.menu.detail")
                .unwrap_or_else(|| theme.get("comment")),
            kind_styles,
        }
    }
}

/// A completion item kind: its name (as shown without icons and in `ui.menu.kind.<name>`), Nerd
/// Font icon, letter, and the syntax scope its icon is colored like.
pub struct Kind {
    pub name: &'static str,
    pub nerd_font: &'static str,
    pub letter: &'static str,
    scope: Option<&'static str>,
}

const fn kind(
    name: &'static str,
    nerd_font: &'static str,
    letter: &'static str,
    scope: Option<&'static str>,
) -> Kind {
    Kind {
        name,
        nerd_font,
        letter,
        scope,
    }
}

pub const KINDS: &[Kind] = &[
    kind("text", "\u{f027f}", "t", Some("ui.text")),
    kind("method", "\u{f01a7}", "m", Some("function.method")),
    kind("function", "\u{f0295}", "f", Some("function")),
    kind("constructor", "\u{f0ad}", "n", Some("constructor")),
    kind("field", "\u{f0722}", "p", Some("variable.other.member")),
    kind("variable", "\u{f002b}", "v", Some("variable")),
    kind("class", "\u{f0831}", "c", Some("type")),
    kind("interface", "\u{f0e8}", "i", Some("type")),
    kind("module", "\u{f487}", "M", Some("namespace")),
    kind("property", "\u{f0722}", "p", Some("variable.other.member")),
    kind("unit", "\u{f046d}", "u", Some("constant.numeric")),
    kind("value", "\u{f03a0}", "V", Some("constant")),
    kind("enum", "\u{f15d}", "E", Some("type.enum")),
    kind("keyword", "\u{f030b}", "k", Some("keyword")),
    kind("snippet", "\u{f0c4}", "s", Some("special")),
    kind("color", "\u{f03d8}", "C", None),
    kind("file", "\u{f0219}", "F", Some("ui.text.directory")),
    kind("reference", "\u{f0207}", "r", Some("variable")),
    kind("folder", "\u{f024b}", "D", Some("ui.text.directory")),
    kind("enum_member", "\u{f02b}", "e", Some("type.enum.variant")),
    kind("constant", "\u{f03ff}", "K", Some("constant")),
    kind("struct", "\u{f0645}", "S", Some("type")),
    kind("event", "\u{f0e7}", "z", Some("keyword")),
    kind("operator", "\u{f0195}", "o", Some("operator")),
    kind("type_param", "\u{f0284}", "T", Some("type.parameter")),
    // Non-LSP completions.
    kind("word", "\u{f027f}", "w", Some("ui.text")),
    kind("path", "\u{f0219}", "F", Some("ui.text.directory")),
];

pub fn find_kind(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.name == name)
}

fn lsp_kind_name(kind: lsp::CompletionItemKind) -> Option<&'static str> {
    Some(match kind {
        lsp::CompletionItemKind::TEXT => "text",
        lsp::CompletionItemKind::METHOD => "method",
        lsp::CompletionItemKind::FUNCTION => "function",
        lsp::CompletionItemKind::CONSTRUCTOR => "constructor",
        lsp::CompletionItemKind::FIELD => "field",
        lsp::CompletionItemKind::VARIABLE => "variable",
        lsp::CompletionItemKind::CLASS => "class",
        lsp::CompletionItemKind::INTERFACE => "interface",
        lsp::CompletionItemKind::MODULE => "module",
        lsp::CompletionItemKind::PROPERTY => "property",
        lsp::CompletionItemKind::UNIT => "unit",
        lsp::CompletionItemKind::VALUE => "value",
        lsp::CompletionItemKind::ENUM => "enum",
        lsp::CompletionItemKind::KEYWORD => "keyword",
        lsp::CompletionItemKind::SNIPPET => "snippet",
        lsp::CompletionItemKind::COLOR => "color",
        lsp::CompletionItemKind::FILE => "file",
        lsp::CompletionItemKind::REFERENCE => "reference",
        lsp::CompletionItemKind::FOLDER => "folder",
        lsp::CompletionItemKind::ENUM_MEMBER => "enum_member",
        lsp::CompletionItemKind::CONSTANT => "constant",
        lsp::CompletionItemKind::STRUCT => "struct",
        lsp::CompletionItemKind::EVENT => "event",
        lsp::CompletionItemKind::OPERATOR => "operator",
        lsp::CompletionItemKind::TYPE_PARAMETER => "type_param",
        kind => {
            log::error!("Received unknown completion item kind: {:?}", kind);
            return None;
        }
    })
}

/// The color of an LSP `Color` completion: servers tend to end its documentation with a
/// `#rrggbb` hex code.
fn color_swatch(item: &lsp::CompletionItem) -> Option<Color> {
    let text = match item.documentation.as_ref()? {
        lsp::Documentation::String(text) => text,
        lsp::Documentation::MarkupContent(lsp::MarkupContent { value, .. }) => value,
    };
    Color::from_hex(text.get(text.len().checked_sub(7)?..)?).ok()
}

/// Cuts `text` to `max` columns, ending it with `…` if anything was cut.
fn truncate(text: &str, max: usize) -> Cow<'_, str> {
    if text.width() <= max {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut width = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if width + w + 1 > max {
            break;
        }
        width += w;
        out.push(c);
    }
    out.push('…');
    Cow::Owned(out)
}

/// Maximum width of the detail after a label.
const MAX_DETAIL_WIDTH: usize = 40;

impl menu::Item for CompletionItem {
    type Data = CompletionRowData;

    fn format(&self, data: &Self::Data) -> menu::Row<'_> {
        let (label, kind_name, raw_kind, deprecated, swatch, detail) = match self {
            CompletionItem::Lsp(LspCompletionItem { item, .. }) => {
                let deprecated = item.deprecated.unwrap_or_default()
                    || item
                        .tags
                        .as_ref()
                        .is_some_and(|tags| tags.contains(&lsp::CompletionItemTag::DEPRECATED));
                let kind = item.kind.and_then(lsp_kind_name);
                let swatch = (kind == Some("color"))
                    .then(|| color_swatch(item))
                    .flatten();
                // `labelDetails.detail` (e.g. a signature) right after the label, then the
                // description or the detail (e.g. a type or module).
                let details = item.label_details.as_ref();
                let inline = details.and_then(|details| details.detail.as_deref());
                let description = details
                    .and_then(|details| details.description.as_deref())
                    .or(item.detail.as_deref());
                let detail = match (inline, description) {
                    (Some(inline), Some(description)) => format!("{inline} {description}"),
                    (Some(text), None) | (None, Some(text)) => text.to_string(),
                    (None, None) => String::new(),
                };
                (
                    item.label.as_str(),
                    kind,
                    kind.unwrap_or(""),
                    deprecated,
                    swatch,
                    detail,
                )
            }
            CompletionItem::Other(core::CompletionItem { label, kind, .. }) => {
                // Path completions of special files (links, sockets, ...) look like files.
                let name = find_kind(kind)
                    .map(|kind| kind.name)
                    .or_else(|| (!kind.is_empty()).then_some("file"));
                (
                    label.as_ref(),
                    name,
                    kind.as_ref(),
                    false,
                    None,
                    String::new(),
                )
            }
        };
        let kind = kind_name.and_then(find_kind);

        let base = if deprecated {
            Style::default().add_modifier(Modifier::CROSSED_OUT)
        } else if matches!(kind_name, Some("folder")) {
            data.dir_style
        } else {
            Style::default()
        };

        // The label, with the characters matching the filter highlighted.
        let mut spans = Vec::new();
        let matched = match_indices(label, &data.filter);
        let mut matched = matched.iter().peekable();
        let mut run = String::new();
        let mut run_matched = false;
        for (i, c) in label.chars().enumerate() {
            let is_match = matched.next_if(|&&idx| idx as usize == i).is_some();
            if is_match != run_matched && !run.is_empty() {
                let style = if run_matched {
                    base.patch(data.match_style)
                } else {
                    base
                };
                spans.push(Span::styled(std::mem::take(&mut run), style));
            }
            run_matched = is_match;
            run.push(c);
        }
        if !run.is_empty() {
            let style = if run_matched {
                base.patch(data.match_style)
            } else {
                base
            };
            spans.push(Span::styled(run, style));
        }
        if data.detail && !detail.is_empty() {
            // A signature over several lines (`def dump(\n    obj: Any, ...`) on one.
            let detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
            let detail = detail.replace("( ", "(").replace(" )", ")");
            // a signature like `(a: int)` reads best right after the name
            let sep = if detail.starts_with('(') { "" } else { " " };
            spans.push(Span::styled(
                format!("{sep}{}", truncate(&detail, MAX_DETAIL_WIDTH)),
                data.detail_style,
            ));
        }
        let label = menu::Cell::from(Spans::from(spans));

        let icon_style = kind_name
            .and_then(|name| data.kind_styles.get(name).copied())
            .unwrap_or_default();
        let icon = |text: &'static str| match swatch {
            Some(color) => Span::styled("■", Style::default().fg(color)),
            None => Span::styled(text, icon_style),
        };
        match data.icons {
            CompletionIcons::NerdFont => {
                let icon = icon(kind.map_or(" ", |kind| kind.nerd_font));
                menu::Row::new([menu::Cell::from(icon), label])
            }
            CompletionIcons::Letters => {
                let icon = icon(kind.map_or(" ", |kind| kind.letter));
                menu::Row::new([menu::Cell::from(icon), label])
            }
            CompletionIcons::None => {
                let kind = match swatch {
                    Some(color) => Spans::from(vec![
                        Span::raw("color "),
                        Span::styled("■", Style::default().fg(color)),
                    ]),
                    None => Spans::from(raw_kind),
                };
                menu::Row::new([label, menu::Cell::from(kind)])
            }
        }
    }
}

/// The text accepting `item` inserts (first line only, snippets up to their first tabstop).
fn insert_text(item: &CompletionItem) -> Cow<'_, str> {
    let text = match item {
        CompletionItem::Lsp(LspCompletionItem { item, .. }) => {
            let text = match &item.text_edit {
                Some(lsp::CompletionTextEdit::Edit(edit)) => edit.new_text.as_str(),
                Some(lsp::CompletionTextEdit::InsertAndReplace(edit)) => edit.new_text.as_str(),
                None => item.insert_text.as_deref().unwrap_or(&item.label),
            };
            if item.insert_text_format == Some(lsp::InsertTextFormat::SNIPPET) {
                text.split('$').next().unwrap_or_default()
            } else {
                text
            }
        }
        CompletionItem::Other(core::CompletionItem { label, .. }) => label,
    };
    Cow::Borrowed(text.lines().next().unwrap_or_default())
}

/// What is left of `text` after `typed`, if it starts with it.
fn ghost_suffix(text: &str, typed: &str) -> Option<String> {
    let rest = text.strip_prefix(typed)?;
    (!rest.is_empty()).then(|| rest.to_string())
}

/// The char indices of `label` matched by `filter`, sorted.
fn match_indices(label: &str, filter: &str) -> Vec<u32> {
    if filter.is_empty() {
        return Vec::new();
    }
    let mut matcher = MATCHER.lock();
    matcher.config = Config::DEFAULT;
    let pattern = Atom::new(
        filter,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
        false,
    );
    let mut buf = Vec::new();
    let mut indices = Vec::new();
    pattern.indices(Utf32Str::new(label, &mut buf), &mut matcher, &mut indices);
    indices.sort_unstable();
    indices.dedup();
    indices
}

/// Wraps a Menu.
pub struct Completion {
    popup: Popup<Menu<CompletionItem>>,
    /// VS Code-style keys: the first item is always highlighted.
    vscode_keys: bool,
    #[allow(dead_code)]
    trigger_offset: usize,
    filter: String,
    // TODO: move to helix-view/central handler struct in the future
    resolve_handler: ResolveHandler,
}

impl Completion {
    pub const ID: &'static str = "completion";

    pub fn new(editor: &Editor, items: Vec<CompletionItem>, trigger_offset: usize) -> Self {
        let config = editor.config();
        let vscode_keys = config.completion_menu.keys == CompletionKeys::Vscode;
        // With VS Code keys, moving the highlight doesn't insert: the ghost text previews it.
        let preview_completion_insert = config.preview_completion_insert && !vscode_keys;
        let replace_mode = config.completion_replace;
        let max_width = config.completion_menu.max_width;
        drop(config);

        // Then create the menu
        let data = CompletionRowData::new(editor);
        let menu = Menu::new(items, data, move |editor: &mut Editor, item, event| {
            let (view, doc) = current!(editor);

            macro_rules! language_server {
                ($item:expr) => {
                    match editor
                        .language_servers
                        .get_by_id($item.provider)
                    {
                        Some(ls) => ls,
                        None => {
                            editor.set_error("completions are outdated");
                            // TODO close the completion menu somehow,
                            // currently there is no trivial way to access the EditorView to close the completion menu
                            return;
                        }
                    }
                };
            }

            match event {
                PromptEvent::Abort => {}
                PromptEvent::Update if preview_completion_insert => {
                    // Update creates "ghost" transactions which are not sent to the
                    // lsp server to avoid messing up re-requesting completions. Once a
                    // completion has been selected (with tab, c-n or c-p) it's always accepted whenever anything
                    // is typed. The only way to avoid that is to explicitly abort the completion
                    // with c-c. This will remove the "ghost" transaction.
                    //
                    // The ghost transaction is modeled with a transaction that is not sent to the LS.
                    // (apply_temporary) and a savepoint. It's extremely important this savepoint is restored
                    // (also without sending the transaction to the LS) *before any further transaction is applied*.
                    // Otherwise incremental sync breaks (since the state of the LS doesn't match the state the transaction
                    // is applied to).
                    if matches!(editor.last_completion, Some(CompleteAction::Triggered)) {
                        editor.last_completion = Some(CompleteAction::Selected {
                            savepoint: doc.savepoint(view),
                        })
                    }
                    let item = item.unwrap();
                    let context = &editor.handlers.completions.active_completions[&item.provider()];
                    // if more text was entered, remove it
                    doc.restore(view, &context.savepoint, false);
                    // always present here

                    match item {
                        CompletionItem::Lsp(item) => {
                            let (transaction, _) = lsp_item_to_transaction(
                                doc,
                                view.id,
                                &item.item,
                                language_server!(item).offset_encoding(),
                                trigger_offset,
                                replace_mode,
                            );
                            doc.apply_temporary(&transaction, view.id)
                        }
                        CompletionItem::Other(core::CompletionItem { transaction, .. }) => {
                            doc.apply_temporary(transaction, view.id)
                        }
                    };
                }
                PromptEvent::Update => {}
                PromptEvent::Validate => {
                    if let Some(CompleteAction::Selected { savepoint }) =
                        editor.last_completion.take()
                    {
                        doc.restore(view, &savepoint, false);
                    }

                    let item = item.unwrap();
                    let context = &editor.handlers.completions.active_completions[&item.provider()];
                    // if more text was entered, remove it
                    doc.restore(view, &context.savepoint, true);
                    // save an undo checkpoint before the completion
                    doc.append_changes_to_history(view);

                    // item always present here
                    let (transaction, additional_edits, snippet, command) = match item.clone() {
                        CompletionItem::Lsp(mut item) => {
                            let language_server = language_server!(item);

                            // resolve item if not yet resolved
                            if !item.resolved {
                                if let Some(resolved_item) = Self::resolve_completion_item(
                                    language_server,
                                    item.item.clone(),
                                ) {
                                    item.item = resolved_item;
                                }
                            };

                            let encoding = language_server.offset_encoding();
                            let (transaction, snippet) = lsp_item_to_transaction(
                                doc,
                                view.id,
                                &item.item,
                                encoding,
                                trigger_offset,
                                replace_mode,
                            );
                            let add_edits = item.item.additional_text_edits;
                            let command = item.item.command.map(|command| (command, item.provider));

                            (
                                transaction,
                                add_edits.map(|edits| (edits, encoding)),
                                snippet,
                                command,
                            )
                        }
                        CompletionItem::Other(core::CompletionItem { transaction, .. }) => {
                            (transaction, None, None, None)
                        }
                    };

                    let original = doc.text().clone();
                    doc.apply(&transaction, view.id);
                    let placeholder = snippet.is_some();
                    if let Some(snippet) = snippet {
                        doc.active_snippet = match doc.active_snippet.take() {
                            Some(active) => active.insert_subsnippet(snippet),
                            None => ActiveSnippet::new(snippet),
                        };
                    }

                    editor.last_completion = Some(CompleteAction::Applied {
                        trigger_offset,
                        changes: completion_changes(&transaction, trigger_offset),
                        placeholder,
                    });

                    // TODO: add additional _edits to completion_changes?
                    if let Some((additional_edits, offset_encoding)) = additional_edits {
                        if !additional_edits.is_empty() {
                            // The spec places these in the text before the completion.
                            let edits = util::generate_transaction_from_edits(
                                &original,
                                additional_edits,
                                offset_encoding, // TODO: should probably transcode in Client
                            );
                            let completion = transaction.changes();
                            let changes: Vec<_> = edits
                                .changes_iter()
                                .map(|(from, to, text)| {
                                    if from == to {
                                        let pos = completion.map_pos(from, Assoc::Before);
                                        (pos, pos, text)
                                    } else {
                                        let from = completion.map_pos(from, Assoc::After);
                                        let to = completion.map_pos(to, Assoc::Before).max(from);
                                        (from, to, text)
                                    }
                                })
                                .collect();
                            let transaction = Transaction::change(doc.text(), changes.into_iter());
                            doc.apply(&transaction, view.id);
                        }
                    }
                    if let Some((command, server_id)) = command {
                        editor.execute_lsp_command(command, server_id);
                    }
                    // we could have just inserted a trigger char (like a `crate::` completion for rust
                    // so we want to retrigger immediately when accepting a completion.
                    trigger_auto_completion(editor, true);
                }
            };

            // In case the popup was deleted because of an intersection w/ the auto-complete menu.
            if event != PromptEvent::Update {
                editor
                    .handlers
                    .trigger_signature_help(SignatureHelpInvoked::Automatic, editor);
            }
        });

        let menu = menu.vscode_keys(vscode_keys).max_width(Some(max_width));
        let popup = Popup::new(Self::ID, menu)
            .with_scrollbar(false)
            .ignore_escape_key(true);

        let (view, doc) = current_ref!(editor);
        let text = doc.text().slice(..);
        let cursor = doc.selection(view.id).primary().cursor(text);
        let offset = text
            .chars_at(cursor)
            .reversed()
            .take_while(|ch| chars::char_is_word(*ch))
            .count();
        let start_offset = cursor.saturating_sub(offset);

        let fragment = doc.text().slice(start_offset..cursor);
        let mut completion = Self {
            popup,
            vscode_keys,
            trigger_offset,
            // TODO: expand nucleo api to allow moving straight to a Utf32String here
            // and avoid allocation during matching
            filter: String::from(fragment),
            resolve_handler: ResolveHandler::new(),
        };

        // need to recompute immediately in case start_offset != trigger_offset
        completion.score(false);
        completion.after_filter_change();

        completion
    }

    fn score(&mut self, incremental: bool) {
        let pattern = &self.filter;
        let mut matcher = MATCHER.lock();
        matcher.config = Config::DEFAULT;
        // slight preference towards prefix matches
        matcher.config.prefer_prefix = true;
        let pattern = Atom::new(
            pattern,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
            false,
        );
        let mut buf = Vec::new();
        let (matches, options) = self.popup.contents_mut().update_options();
        if incremental {
            matches.retain_mut(|(index, score)| {
                let option = &options[*index as usize];
                let text = option.filter_text();
                let new_score = pattern.score(Utf32Str::new(text, &mut buf), &mut matcher);
                match new_score {
                    Some(new_score) => {
                        *score = new_score as u32 / 2;
                        true
                    }
                    None => false,
                }
            })
        } else {
            matches.clear();
            matches.extend(options.iter().enumerate().filter_map(|(i, option)| {
                let text = option.filter_text();
                pattern
                    .score(Utf32Str::new(text, &mut buf), &mut matcher)
                    .map(|score| (i as u32, score as u32 / 3))
            }));
        }
        // Nucleo is meant as an FZF-like fuzzy matcher and only hides matches that are truly
        // impossible - as in the sequence of characters just doesn't appear. That doesn't work
        // well for completions with multiple language servers where all completions of the next
        // server are below the current one (so you would get good suggestions from the second
        // server below those of the first). Setting a reasonable cutoff below which to move bad
        // completions out of the way helps with that.
        //
        // The score computation is a heuristic derived from Nucleo internal constants that may
        // move upstream in the future. I want to test this out here to settle on a good number.
        let min_score = (7 + pattern.needle_text().len() as u32 * 14) / 3;
        // Like VS Code: items starting with what was typed come first (`che` ranks
        // `checked_add` above `unchecked_add`, even when the server preselects the latter),
        // then the fuzzy score, then the server's order.
        let typed = self.filter.to_lowercase();
        let is_prefix = |text: &str| {
            text.len() >= typed.len()
                && text
                    .get(..typed.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(&typed))
        };
        matches.sort_by_cached_key(|&(i, score)| {
            let option = &options[i as usize];
            (
                score <= min_score,
                !is_prefix(option.filter_text()),
                // Servers preselect e.g. items of the expected type: first among equal matches.
                Reverse(option.preselect()),
                option.provider_priority(),
                Reverse(score),
                option.sort_text().to_string(),
                i,
            )
        });
    }

    /// Synchronously resolve the given completion item. This is used when
    /// accepting a completion.
    fn resolve_completion_item(
        language_server: &helix_lsp::Client,
        completion_item: lsp::CompletionItem,
    ) -> Option<lsp::CompletionItem> {
        if !matches!(
            language_server.capabilities().completion_provider,
            Some(lsp::CompletionOptions {
                resolve_provider: Some(true),
                ..
            })
        ) {
            return None;
        }
        let future = language_server.resolve_completion_item(&completion_item);
        let response = helix_lsp::block_on(future);
        match response {
            Ok(item) => Some(item),
            Err(err) => {
                log::error!("Failed to resolve completion item: {}", err);
                None
            }
        }
    }

    /// Appends (`c: Some(c)`) or removes (`c: None`) a character to/from the filter
    /// this should be called whenever the user types or deletes a character in insert mode.
    pub fn update_filter(&mut self, c: Option<char>) {
        // recompute menu based on matches
        let menu = self.popup.contents_mut();
        match c {
            Some(c) => self.filter.push(c),
            None => {
                self.filter.pop();
                if self.filter.is_empty() {
                    menu.clear();
                    return;
                }
            }
        }
        self.score(c.is_some());
        self.popup.contents_mut().reset_cursor();
        self.after_filter_change();
    }

    /// Passes the filter on for highlighting matches, and highlights the first item with VS
    /// Code keys.
    fn after_filter_change(&mut self) {
        let menu = self.popup.contents_mut();
        menu.data_mut().filter.clone_from(&self.filter);
        if self.vscode_keys {
            menu.highlight_first();
        }
    }

    pub fn replace_provider_completions(
        &mut self,
        response: &mut CompletionResponse,
        is_incomplete: bool,
    ) {
        let menu = self.popup.contents_mut();
        let (_, options) = menu.update_options();
        if is_incomplete {
            options.retain(|item| item.provider() != response.provider)
        }
        response.take_items(options);
        self.score(false);
        let menu = self.popup.contents_mut();
        menu.ensure_cursor_in_bounds();
        self.after_filter_change();
    }

    pub fn is_empty(&self) -> bool {
        self.popup.contents().is_empty()
    }

    /// Whether the menu uses VS Code keys, where only a real enter accepts.
    pub fn vscode_keys(&self) -> bool {
        self.vscode_keys
    }

    /// The rest of the highlighted item (or, when nothing is highlighted, of the best match) after
    /// what has been typed, to show as ghost text after the cursor. `None` when a highlighted item
    /// is already inserted into the text (`preview-completion-insert`), or the item doesn't start
    /// with what was typed.
    pub fn ghost_text(&self, preview_completion_insert: bool) -> Option<String> {
        let menu = self.popup.contents();
        let item = match menu.selection() {
            Some(item) if self.vscode_keys || !preview_completion_insert => item,
            Some(_) => return None,
            None => menu.first()?,
        };
        ghost_suffix(&insert_text(item), &self.filter)
    }

    pub fn replace_item(
        &mut self,
        old_item: &impl PartialEq<CompletionItem>,
        new_item: CompletionItem,
    ) {
        self.popup.contents_mut().replace_option(old_item, new_item);
    }

    pub fn area(&mut self, viewport: Rect, editor: &Editor) -> Rect {
        self.popup.area(viewport, editor)
    }
}

impl Component for Completion {
    fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        // Right accepts the highlighted item, or the best match (what the ghost text shows) when
        // nothing is highlighted. After a fully typed word it moves the cursor, as usual.
        if matches!(event, Event::Key(key) if *key == crate::key!(Right)) {
            let menu = self.popup.contents_mut();
            let inserted = !self.vscode_keys && menu.selection().is_some();
            if !inserted {
                match menu.selection().or_else(|| menu.first()) {
                    Some(item) if insert_text(item) != self.filter.as_str() => (),
                    _ => return EventResult::Ignored(None),
                }
                if menu.selection().is_none() {
                    menu.move_down();
                }
            }
            return self.popup.handle_event(&Event::Key(crate::key!(Enter)), cx);
        }
        // With VS Code keys, enter after a fully typed word is a newline, not a no-op accept.
        if self.vscode_keys && matches!(event, Event::Key(key) if *key == crate::key!(Enter)) {
            let menu = self.popup.contents();
            if menu
                .selection()
                .is_some_and(|item| insert_text(item) == self.filter.as_str())
            {
                return EventResult::Ignored(None);
            }
        }
        self.popup.handle_event(event, cx)
    }

    fn required_size(&mut self, viewport: (u16, u16)) -> Option<(u16, u16)> {
        self.popup.required_size(viewport)
    }

    fn render(&mut self, area: Rect, surface: &mut Surface, cx: &mut Context) {
        self.popup.render(area, surface, cx);

        // if we have a selection, render a markdown popup on top/below with info
        let option = match self.popup.contents_mut().selection_mut() {
            Some(option) => option,
            None => return,
        };
        if let CompletionItem::Lsp(option) = option {
            self.resolve_handler.ensure_item_resolved(cx.editor, option);
        }
        // need to render:
        // option.detail
        // ---
        // option.documentation

        let Some(coords) = cx.editor.cursor().0 else {
            return;
        };
        let cursor_pos = coords.row as u16;
        let doc = doc!(cx.editor);
        let language = doc.language_name().unwrap_or("");

        let markdowned = |lang: &str, detail: Option<&str>, doc: Option<&str>| {
            let md = match (detail, doc) {
                (Some(detail), Some(doc)) => format!("```{lang}\n{detail}\n```\n{doc}"),
                (Some(detail), None) => format!("```{lang}\n{detail}\n```"),
                (None, Some(doc)) => doc.to_string(),
                (None, None) => String::new(),
            };
            Markdown::new(md, cx.editor.syn_loader.clone())
        };

        let mut markdown_doc = match option {
            CompletionItem::Lsp(option) => match &option.item.documentation {
                Some(lsp::Documentation::String(contents))
                | Some(lsp::Documentation::MarkupContent(lsp::MarkupContent {
                    kind: lsp::MarkupKind::PlainText,
                    value: contents,
                })) => {
                    // TODO: convert to wrapped text
                    markdowned(language, option.item.detail.as_deref(), Some(contents))
                }
                Some(lsp::Documentation::MarkupContent(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: contents,
                })) => {
                    // TODO: set language based on doc scope
                    markdowned(language, option.item.detail.as_deref(), Some(contents))
                }
                None if option.item.detail.is_some() => {
                    // TODO: set language based on doc scope
                    markdowned(language, option.item.detail.as_deref(), None)
                }
                None => return,
            },
            CompletionItem::Other(option) => {
                let Some(doc) = option.documentation.as_deref() else {
                    return;
                };
                markdowned(language, None, Some(doc))
            }
        };

        let popup_area = self.popup.area(area, cx.editor);
        let doc_width_available = area.width.saturating_sub(popup_area.right());
        let doc_area = if doc_width_available > 30 {
            let mut doc_width = doc_width_available;
            let mut doc_height = area.height.saturating_sub(popup_area.top());
            let x = popup_area.right();
            let y = popup_area.top();

            if let Some((rel_width, rel_height)) =
                markdown_doc.required_size((doc_width, doc_height))
            {
                doc_width = rel_width.min(doc_width);
                // Cards side by side line up: as tall as the menu, if the docs are shorter.
                let rel_height = if cx.editor.config().fancy {
                    rel_height.max(popup_area.height)
                } else {
                    rel_height
                };
                doc_height = rel_height.min(doc_height);
            }
            Rect::new(x, y, doc_width, doc_height)
        } else {
            // Documentation should not cover the cursor or the completion popup
            // Completion popup could be above or below the current line
            let avail_height_above = cursor_pos.min(popup_area.top()).saturating_sub(1);
            let avail_height_below = area
                .height
                .saturating_sub(cursor_pos.max(popup_area.bottom()) + 1 /* padding */);
            let (y, avail_height) = if avail_height_below >= avail_height_above {
                (
                    area.height.saturating_sub(avail_height_below),
                    avail_height_below,
                )
            } else {
                (0, avail_height_above)
            };
            if avail_height <= 1 {
                return;
            }

            Rect::new(0, y, area.width, avail_height.min(15))
        };

        // clear area
        let background = cx.editor.theme.get("ui.popup");
        let fancy = cx.editor.config().fancy;
        let shadow = cx.editor.config().popup.shadow;
        if fancy {
            // The markdown keeps a margin, where the card's edges go.
            let style = super::frame::card_style(&cx.editor.theme, background);
            super::frame::card(surface, doc_area, style, &cx.editor.theme, shadow);
        } else {
            surface.clear_with(doc_area, background);
            if cx.editor.popup_border() {
                use tui::widgets::{Block, Widget};
                Widget::render(Block::bordered(), doc_area, surface);
            }
        }

        markdown_doc.render(doc_area, surface, cx);

        if shadow && !fancy {
            super::frame::shadow(surface, doc_area, &cx.editor.theme);
        }
    }
}
fn lsp_item_to_transaction(
    doc: &Document,
    view_id: ViewId,
    item: &lsp::CompletionItem,
    offset_encoding: OffsetEncoding,
    trigger_offset: usize,
    replace_mode: bool,
) -> (Transaction, Option<RenderedSnippet>) {
    let selection = doc.selection(view_id);
    let text = doc.text().slice(..);
    let primary_cursor = selection.primary().cursor(text);

    let (edit_offset, new_text) = if let Some(edit) = &item.text_edit {
        let edit = match edit {
            lsp::CompletionTextEdit::Edit(edit) => edit.clone(),
            lsp::CompletionTextEdit::InsertAndReplace(item) => {
                let range = if replace_mode {
                    item.replace
                } else {
                    item.insert
                };
                lsp::TextEdit::new(range, item.new_text.clone())
            }
        };

        let Some(range) = util::lsp_range_to_range(doc.text(), edit.range, offset_encoding) else {
            return (Transaction::new(doc.text()), None);
        };

        let start_offset = range.anchor as i128 - primary_cursor as i128;
        let end_offset = range.head as i128 - primary_cursor as i128;

        (Some((start_offset, end_offset)), edit.new_text)
    } else {
        let new_text = item
            .insert_text
            .clone()
            .unwrap_or_else(|| item.label.clone());
        // check that we are still at the correct savepoint
        // we can still generate a transaction regardless but if the
        // document changed (and not just the selection) then we will
        // likely delete the wrong text (same if we applied an edit sent by the LS)
        debug_assert!(primary_cursor == trigger_offset);
        (None, new_text)
    };

    if matches!(item.kind, Some(lsp::CompletionItemKind::SNIPPET))
        || matches!(
            item.insert_text_format,
            Some(lsp::InsertTextFormat::SNIPPET)
        )
    {
        let Ok(snippet) = Snippet::parse(&new_text) else {
            log::error!("Failed to parse snippet: {new_text:?}",);
            return (Transaction::new(doc.text()), None);
        };
        let (transaction, snippet) = util::generate_transaction_from_snippet(
            doc.text(),
            selection,
            edit_offset,
            replace_mode,
            snippet,
            &mut doc.snippet_ctx(),
        );
        (transaction, Some(snippet))
    } else {
        let transaction = util::generate_transaction_from_completion_edit(
            doc.text(),
            selection,
            edit_offset,
            replace_mode,
            new_text,
        );
        (transaction, None)
    }
}

fn completion_changes(transaction: &Transaction, trigger_offset: usize) -> Vec<Change> {
    transaction
        .changes_iter()
        .filter(|(start, end, _)| (*start..=*end).contains(&trigger_offset))
        .collect()
}

#[cfg(test)]
mod ghost_test {
    use super::*;

    fn lsp(text: &str, snippet: bool) -> CompletionItem {
        CompletionItem::Lsp(LspCompletionItem {
            item: lsp::CompletionItem {
                label: "label".into(),
                insert_text: Some(text.into()),
                insert_text_format: snippet.then_some(lsp::InsertTextFormat::SNIPPET),
                ..Default::default()
            },
            provider: Default::default(),
            resolved: true,
            provider_priority: 0,
        })
    }

    #[test]
    fn ghost_text() {
        let item = lsp("print", false);
        assert_eq!(
            ghost_suffix(&insert_text(&item), "pri").as_deref(),
            Some("nt")
        );
        assert_eq!(
            ghost_suffix(&insert_text(&item), "").as_deref(),
            Some("print")
        );
        // prefix mismatch (fuzzy match) and nothing left
        assert_eq!(ghost_suffix(&insert_text(&item), "prt"), None);
        assert_eq!(ghost_suffix(&insert_text(&item), "print"), None);
        // snippets stop at the first tabstop, multi-line items at the first line
        let item = lsp("foo($1)$0", true);
        assert_eq!(
            ghost_suffix(&insert_text(&item), "f").as_deref(),
            Some("oo(")
        );
        let item = lsp("if x:\n    pass", false);
        assert_eq!(
            ghost_suffix(&insert_text(&item), "i").as_deref(),
            Some("f x:")
        );
    }

    #[test]
    fn kinds() {
        assert_eq!(find_kind("function").map(|kind| kind.letter), Some("f"));
        assert_eq!(find_kind("word").map(|kind| kind.letter), Some("w"));
        assert!(find_kind("nope").is_none());
        // every LSP kind has an entry
        for kind in 1..=25 {
            let kind: lsp::CompletionItemKind = serde_json::from_value(kind.into()).unwrap();
            let name = lsp_kind_name(kind).unwrap();
            assert!(find_kind(name).is_some(), "{name}");
        }
    }

    #[test]
    fn matches() {
        assert_eq!(match_indices("print", "pi"), vec![0, 2]);
        assert!(match_indices("print", "").is_empty());
    }
}
