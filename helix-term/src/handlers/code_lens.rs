//! Code lenses: the language servers' (`textDocument/codeLens`) and the runnables found by the
//! language's `runnables.scm` query. They are computed when a document opens, when a language
//! server starts or asks for it, and after edits once typing pauses.

use std::{collections::HashSet, time::Duration};

use futures_util::{stream::FuturesUnordered, StreamExt};
use helix_core::{
    syntax::{config::LanguageServerFeature, QueryMatchIterEvent},
    Assoc,
};
use helix_event::{cancelable_future, register_hook};
use helix_lsp::LanguageServerId;
use helix_view::{
    code_lens::{expand_command, CodeLens, CodeLensAction},
    events::{DocumentDidChange, DocumentDidOpen, LanguageServerExited, LanguageServerInitialized},
    handlers::{lsp::CodeLensEvent, Handlers},
    Document, DocumentId, Editor,
};
use tokio::time::Instant;

use crate::job;

#[derive(Default)]
pub(super) struct CodeLensHandler {
    docs: HashSet<DocumentId>,
}

/// Lenses move with the text while typing; they are asked for again once typing pauses.
const DOCUMENT_CHANGE_DEBOUNCE: Duration = Duration::from_millis(500);

/// Language servers compute some lenses (references, implementations) only when resolved: at
/// most this many per document.
const MAX_RESOLVED: usize = 200;

impl helix_event::AsyncHook for CodeLensHandler {
    type Event = CodeLensEvent;

    fn handle_event(&mut self, event: Self::Event, _timeout: Option<Instant>) -> Option<Instant> {
        let CodeLensEvent(doc_id) = event;
        self.docs.insert(doc_id);
        Some(Instant::now() + DOCUMENT_CHANGE_DEBOUNCE)
    }

    fn finish_debounce(&mut self) {
        let docs = std::mem::take(&mut self.docs);
        job::dispatch_blocking(move |editor, _compositor| {
            for doc in docs {
                request_code_lenses(editor, doc);
            }
        });
    }
}

/// The runnables of `doc`: the matches of its language's `runnables.scm` that have a command.
pub fn runnables(editor: &Editor, doc: &Document) -> Vec<CodeLens> {
    let (Some(config), Some(syntax), Some(file)) =
        (doc.language_config(), doc.syntax(), doc.path())
    else {
        return Vec::new();
    };
    if config.runnables.is_empty() {
        return Vec::new();
    }
    let loader = editor.syn_loader.load();
    let text = doc.text().slice(..);
    let root = doc.workspace_root();
    let root_language = syntax.root_language();

    let mut lenses = Vec::new();
    let mut matches = syntax.runnables(text, &loader, ..);
    while let Some(event) = matches.next() {
        let QueryMatchIterEvent::Match(mat) = event else {
            continue;
        };
        if matches.current_language() != root_language {
            continue;
        }
        let Some(query) = loader.runnable_query(root_language) else {
            continue;
        };
        let mut runnable = None;
        let mut name = None;
        for node in mat.nodes.iter() {
            let capture = query.query.capture_name(node.capture);
            if let Some(kind) = capture.strip_prefix("run.") {
                runnable = Some((kind, node.node.byte_range()));
            } else if capture == "name" {
                name = Some(node.node.byte_range());
            }
        }
        let Some((kind, range)) = runnable else {
            continue;
        };
        let Some(template) = config.runnables.get(kind) else {
            continue;
        };
        let name = name
            .map(|range| {
                text.byte_slice(range.start as usize..range.end as usize)
                    .to_string()
            })
            .unwrap_or_default();
        let mut path = enclosing_names(syntax, text, &loader, range.start);
        if !name.is_empty() {
            path.push(name.clone());
        }
        let pos = text.byte_to_char(range.start as usize);
        let line = text.char_to_line(pos);
        let title = match kind {
            "main" => "▶ Run".to_string(),
            "test" => "▶ Run test".to_string(),
            kind => format!("▶ {kind}"),
        };
        lenses.push(CodeLens {
            pos,
            title,
            action: CodeLensAction::Shell {
                command: expand_command(template, file, root, &name, &path.join("::"), line),
                cwd: root.to_path_buf(),
            },
        });
    }
    lenses
}

/// The names of the definitions (from `tags.scm`) that contain `byte`, outermost first, but
/// for the one starting at `byte`.
fn enclosing_names(
    syntax: &helix_core::Syntax,
    text: helix_core::RopeSlice,
    loader: &helix_core::syntax::Loader,
    byte: u32,
) -> Vec<String> {
    let mut names = Vec::new();
    let mut matches = syntax.tags(text, loader, byte..byte + 1);
    while let Some(event) = matches.next() {
        let QueryMatchIterEvent::Match(mat) = event else {
            continue;
        };
        let Some(query) = loader.tag_query(matches.current_language()) else {
            continue;
        };
        let name_capture = query.query.get_capture("name");
        let mut definition = None;
        let mut name = None;
        for node in mat.nodes.iter() {
            if query
                .query
                .capture_name(node.capture)
                .starts_with("definition.")
            {
                definition = Some(node.node.byte_range());
            } else if Some(node.capture) == name_capture {
                name = Some(node.node.byte_range());
            }
        }
        if let (Some(definition), Some(name)) = (definition, name) {
            if definition.start < byte && byte < definition.end {
                let name = text
                    .byte_slice(name.start as usize..name.end as usize)
                    .to_string();
                names.push((definition.start, name));
            }
        }
    }
    names.sort();
    names.dedup();
    names.into_iter().map(|(_, name)| name).collect()
}

/// Recomputes the runnables of a document now, and asks its language servers for lenses.
pub fn request_code_lenses(editor: &mut Editor, doc_id: DocumentId) {
    let config = editor.config();
    let Some(doc) = editor.documents.get(&doc_id) else {
        return;
    };
    if !config.code_lens.enable {
        if let Some(doc) = editor.documents.get_mut(&doc_id) {
            doc.code_lenses.clear();
        }
        return;
    }
    let runnables = runnables(editor, doc);
    let Some(doc) = editor.documents.get_mut(&doc_id) else {
        return;
    };
    // Keep the servers' lenses until they answer.
    let mut lenses = runnables;
    lenses.extend(
        doc.code_lenses
            .iter()
            .filter(|lens| matches!(lens.action, CodeLensAction::Lsp { .. }))
            .cloned(),
    );
    lenses.sort_by_key(|lens| lens.pos);
    doc.code_lenses = lenses;

    if !config.code_lens.lsp {
        doc.code_lenses
            .retain(|lens| matches!(lens.action, CodeLensAction::Shell { .. }));
        return;
    }

    let cancel = doc.code_lens_controller.restart();
    let mut seen = HashSet::new();
    let server_ids: Vec<_> = doc
        .language_servers_with_feature(LanguageServerFeature::CodeLens)
        .map(|ls| ls.id())
        .filter(|id| seen.insert(*id))
        .collect();
    // Buffers without a file have no language servers.
    let Some(url) = doc.url() else {
        return;
    };
    let identifier = helix_lsp::lsp::TextDocumentIdentifier::new(url);
    let doc_text = doc.text().clone();
    let mut futures: FuturesUnordered<_> = server_ids
        .into_iter()
        .filter_map(|server| editor.language_servers.get_by_id(server).cloned())
        .filter_map(|language_server| {
            let server = language_server.id();
            let text = doc_text.clone();
            let offset_encoding = language_server.offset_encoding();
            let request = language_server.text_document_code_lens(identifier.clone())?;
            Some(async move {
                let lenses = request.await?.unwrap_or_default();
                // Resolve the lenses that need it, concurrently.
                let mut resolved = Vec::with_capacity(lenses.len());
                let mut pending = FuturesUnordered::new();
                for lens in lenses {
                    if lens.command.is_some() {
                        resolved.push(lens);
                    } else if pending.len() < MAX_RESOLVED {
                        if let Some(resolve) = language_server.resolve_code_lens(lens) {
                            pending.push(resolve);
                        }
                    }
                }
                while let Some(lens) = pending.next().await {
                    match lens {
                        Ok(lens) => resolved.push(lens),
                        Err(err) => log::debug!("failed to resolve a code lens: {err}"),
                    }
                }
                let lenses: Vec<_> = resolved
                    .into_iter()
                    .filter_map(|lens| {
                        let title = lens.command.as_ref()?.title.trim().to_string();
                        if title.is_empty() {
                            return None;
                        }
                        let pos = helix_lsp::util::lsp_pos_to_pos(
                            &text,
                            lens.range.start,
                            offset_encoding,
                        )?;
                        Some(CodeLens {
                            pos,
                            title,
                            action: CodeLensAction::Lsp {
                                server,
                                lens: Box::new(lens),
                            },
                        })
                    })
                    .collect();
                anyhow::Ok((server, lenses))
            })
        })
        .collect();

    if futures.is_empty() {
        if let Some(doc) = editor.documents.get_mut(&doc_id) {
            doc.code_lenses
                .retain(|lens| matches!(lens.action, CodeLensAction::Shell { .. }));
        }
        return;
    }

    tokio::spawn(async move {
        let mut all = Vec::new();
        let mut answered = HashSet::new();
        loop {
            match cancelable_future(futures.next(), &cancel).await {
                Some(Some(Ok((server, lenses)))) => {
                    answered.insert(server);
                    all.extend(lenses);
                }
                Some(Some(Err(err))) => log::error!("code lens request failed: {err}"),
                Some(None) => break,
                // Cancelled: the document changed.
                None => return,
            }
        }
        job::dispatch(move |editor, _| attach_code_lenses(editor, doc_id, answered, all)).await;
    });
}

fn attach_code_lenses(
    editor: &mut Editor,
    doc_id: DocumentId,
    answered: HashSet<LanguageServerId>,
    lsp_lenses: Vec<CodeLens>,
) {
    let Some(doc) = editor.documents.get_mut(&doc_id) else {
        return;
    };
    // The lenses of the servers that answered are replaced.
    doc.code_lenses.retain(|lens| match &lens.action {
        CodeLensAction::Lsp { server, .. } => !answered.contains(server),
        CodeLensAction::Shell { .. } => true,
    });
    doc.code_lenses.extend(lsp_lenses);
    doc.code_lenses.sort_by_key(|lens| lens.pos);
}

/// For `workspace/codeLens/refresh`.
pub fn request_code_lenses_for_server(editor: &mut Editor, server: LanguageServerId) {
    let docs: Vec<_> = editor
        .documents()
        .filter(|doc| doc.supports_language_server(server))
        .map(|doc| doc.id())
        .collect();
    for doc in docs {
        request_code_lenses(editor, doc);
    }
}

pub(super) fn register_hooks(handlers: &Handlers) {
    register_hook!(move |event: &mut DocumentDidOpen<'_>| {
        request_code_lenses(event.editor, event.doc);
        Ok(())
    });

    let tx = handlers.code_lens.clone();
    register_hook!(move |event: &mut DocumentDidChange<'_>| {
        event.changes.update_positions(
            event
                .doc
                .code_lenses
                .iter_mut()
                .map(|lens| (&mut lens.pos, Assoc::Before)),
        );
        if !event.ghost_transaction {
            event.doc.code_lens_controller.cancel();
            helix_event::send_blocking(&tx, CodeLensEvent(event.doc.id()));
        }
        Ok(())
    });

    register_hook!(move |event: &mut LanguageServerInitialized<'_>| {
        request_code_lenses_for_server(event.editor, event.server_id);
        Ok(())
    });

    register_hook!(move |event: &mut LanguageServerExited<'_>| {
        let server = event.server_id;
        for doc in event.editor.documents_mut() {
            doc.code_lenses.retain(|lens| match &lens.action {
                CodeLensAction::Lsp { server: id, .. } => *id != server,
                CodeLensAction::Shell { .. } => true,
            });
        }
        Ok(())
    });
}
