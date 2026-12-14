//! Shows the LSP hover popup when the mouse rests on a symbol.

use std::sync::atomic::{AtomicU64, Ordering};

use helix_core::Position;
use helix_event::{send_blocking, AsyncHook};
use helix_view::handlers::lsp::MouseHoverEvent;
use helix_view::{DocumentId, Editor, ViewId};
use tokio::time::Instant;

use crate::commands::lsp::{collect_hovers, hover_requests};
use crate::job;
use crate::ui::{lsp::hover::Hover, Popup};

/// The id of the popup, separate from the `hover` command's.
pub const ID: &str = "mouse-hover";

/// Bumped whenever the mouse leaves the hovered symbol, so that answers to earlier requests are
/// dropped.
static GENERATION: AtomicU64 = AtomicU64::new(0);

struct Pending {
    doc: DocumentId,
    view: ViewId,
    pos: usize,
    screen: Position,
}

#[derive(Default)]
pub(super) struct Handler {
    pending: Option<Pending>,
}

impl AsyncHook for Handler {
    type Event = MouseHoverEvent;

    fn handle_event(&mut self, event: Self::Event, _timeout: Option<Instant>) -> Option<Instant> {
        match event {
            MouseHoverEvent::Hover {
                doc,
                view,
                pos,
                row,
                col,
                delay,
            } => {
                self.pending = Some(Pending {
                    doc,
                    view,
                    pos,
                    screen: Position::new(row as usize, col as usize),
                });
                Some(Instant::now() + delay)
            }
            MouseHoverEvent::Cancel => {
                self.pending = None;
                None
            }
        }
    }

    fn finish_debounce(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let generation = GENERATION.load(Ordering::Relaxed);
        job::dispatch_blocking(move |editor, _| request(editor, pending, generation));
    }
}

fn request(editor: &mut Editor, pending: Pending, generation: u64) {
    if !editor.tree.contains(pending.view) || generation != GENERATION.load(Ordering::Relaxed) {
        return;
    }
    let Some(doc) = editor.document(pending.doc) else {
        return;
    };
    if pending.pos >= doc.text().len_chars() {
        return;
    }
    let requests = hover_requests(doc, pending.pos);
    if requests.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let hovers = collect_hovers(requests).await;
        if hovers.is_empty() {
            return;
        }
        job::dispatch(move |editor, compositor| {
            // The mouse moved on while the servers answered.
            if generation != GENERATION.load(Ordering::Relaxed) {
                return;
            }
            let contents = Hover::new(hovers, editor.syn_loader.clone());
            // Popups open below their position, so the symbol stays visible.
            let popup = Popup::new(ID, contents)
                .position(Some(pending.screen))
                .auto_close(true);
            compositor.replace_or_push(ID, popup);
        })
        .await;
    });
}

/// Starts the timer for a hover popup at char `pos` under the mouse at `row`/`col`, dropping
/// any earlier one.
pub fn hover(editor: &Editor, doc: DocumentId, view: ViewId, pos: usize, row: u16, col: u16) {
    GENERATION.fetch_add(1, Ordering::Relaxed);
    let delay = std::time::Duration::from_millis(editor.config().lsp.mouse_hover_delay);
    send_blocking(
        &editor.handlers.mouse_hover,
        MouseHoverEvent::Hover {
            doc,
            view,
            pos,
            row,
            col,
            delay,
        },
    );
}

/// Stops a pending hover popup from showing.
pub fn cancel(editor: &Editor) {
    GENERATION.fetch_add(1, Ordering::Relaxed);
    send_blocking(&editor.handlers.mouse_hover, MouseHoverEvent::Cancel);
}
