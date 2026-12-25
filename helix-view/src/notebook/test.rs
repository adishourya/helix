use helix_core::{Rope, Transaction};

use super::*;

/// Written by nbformat (see the `nbformat.write` call that created it), with code, markdown and
/// raw cells, every kind of output and non-ASCII text.
const SAMPLE: &str = include_str!("sample.ipynb");

const SAMPLE_TEXT: &str = "\
# %% [markdown]
# # Title
#
# Some *markdown* — ünïcode
#
# #hashtag

# %%
import numpy as np
x = np.arange(3)
x

# %%
print('hi')
print('there')

# %%

# %%
1/0

# %%
plot()

# %% [raw]
# raw
# text

# %%
def f():
    return 1

";

#[test]
fn parse_gives_percent_text() {
    let (text, notebook) = Notebook::parse(SAMPLE).unwrap();
    assert_eq!(SAMPLE_TEXT, text);
    assert_eq!(8, notebook.cells().len());
    assert_eq!(Some("python"), notebook.language());
}

#[test]
fn round_trip_is_byte_identical() {
    let (text, notebook) = Notebook::parse(SAMPLE).unwrap();
    assert_eq!(SAMPLE, notebook.serialize(&Rope::from(text)));
}

fn edit(text: &mut Rope, notebook: &mut Notebook, from: usize, to: usize, insert: &str) {
    let transaction = Transaction::change(text, [(from, to, Some(insert.into()))].into_iter());
    transaction.apply(text);
    notebook.apply(transaction.changes(), text.slice(..));
}

fn ids(notebook: &Notebook) -> Vec<&str> {
    notebook
        .cells()
        .iter()
        .map(|cell| cell.id.as_deref().unwrap())
        .collect()
}

fn reparse(notebook: &Notebook, text: &Rope) -> Value {
    serde_json::from_str(&notebook.serialize(text)).unwrap()
}

#[test]
fn edits_keep_cells_attached() {
    let (text, mut notebook) = Notebook::parse(SAMPLE).unwrap();
    let mut text = Rope::from(text);

    // Insert lines above a marker, type after a marker and open a line below it.
    let print_marker = text.line_to_char(12);
    edit(
        &mut text,
        &mut notebook,
        print_marker,
        print_marker,
        "y = 2\n\n",
    );
    let marker_end = text.line_to_char(14) + 4;
    edit(&mut text, &mut notebook, marker_end, marker_end, " title");
    let marker_end = marker_end + " title".len();
    edit(
        &mut text,
        &mut notebook,
        marker_end,
        marker_end,
        "\nimport os",
    );

    assert_eq!(
        vec![
            "cell0000", "cell0001", "cell0002", "cell0003", "cell0004", "cell0005", "cell0006",
            "cell0007"
        ],
        ids(&notebook)
    );
    let json = reparse(&notebook, &text);
    let cell = &json["cells"][2];
    assert_eq!(
        serde_json::json!(["hi\n", "there\n"]),
        cell["outputs"][0]["text"]
    );
    assert_eq!(
        serde_json::json!(["import os\n", "print('hi')\n", "print('there')"]),
        cell["source"]
    );
    assert_eq!(
        serde_json::json!([
            "import numpy as np\n",
            "x = np.arange(3)\n",
            "x\n",
            "\n",
            "y = 2"
        ]),
        json["cells"][1]["source"]
    );
}

#[test]
fn new_and_deleted_markers() {
    let (text, mut notebook) = Notebook::parse(SAMPLE).unwrap();
    let mut text = Rope::from(text);

    // Split the first code cell in two.
    let line = text.line_to_char(10);
    edit(&mut text, &mut notebook, line, line, "\n# %%\n");
    assert_eq!(9, notebook.cells().len());
    let new = &notebook.cells()[2];
    assert!(new.outputs.is_empty());
    assert!(!ids(&notebook)[..2].contains(&new.id.as_deref().unwrap()));
    // The outputs stay with the original cell.
    assert_eq!(1, notebook.cells()[1].outputs.len());

    // Delete the marker of the `print` cell: it merges into the cell above.
    let marker = text.line_to_char(14);
    let next = text.line_to_char(15);
    assert_eq!("# %%\n", text.slice(marker..next).to_string());
    edit(&mut text, &mut notebook, marker, next, "");
    assert_eq!(8, notebook.cells().len());
    assert!(!ids(&notebook).contains(&"cell0002"));

    // Undoing the deletion brings the cell and its outputs back.
    edit(&mut text, &mut notebook, marker, marker, "# %%\n");
    assert_eq!("cell0002", notebook.cells()[3].id.as_deref().unwrap());
    assert_eq!(1, notebook.cells()[3].outputs.len());
}

#[test]
fn stale_outputs() {
    let (text, mut notebook) = Notebook::parse(SAMPLE).unwrap();
    let mut text = Rope::from(text);
    let source = |_notebook: &Notebook, text: &Rope, i: usize| {
        let ranges = cell_ranges(text.slice(..));
        cell_source(text.slice(..), &ranges[i], i + 1 == ranges.len())
    };

    let original = source(&notebook, &text, 1);
    assert!(!notebook.cells()[1].is_stale(&original));

    let pos = text.line_to_char(9);
    edit(&mut text, &mut notebook, pos, pos, "# changed\n");
    let changed = source(&notebook, &text, 1);
    assert!(notebook.cells()[1].is_stale(&changed));

    notebook.cells_mut()[1].start_execution(&changed);
    assert!(!notebook.cells()[1].is_stale(&changed));
    assert!(notebook.cells()[1].outputs.is_empty());
}

#[test]
fn markers() {
    let marker = |line: &str| parse_marker(Rope::from(line).slice(..));
    assert_eq!(Some(CellKind::Code), marker("# %%"));
    assert_eq!(Some(CellKind::Code), marker("#%%"));
    assert_eq!(Some(CellKind::Code), marker("  # %% some title"));
    assert_eq!(Some(CellKind::Markdown), marker("# %% [markdown]"));
    assert_eq!(Some(CellKind::Markdown), marker("#%% [md]"));
    assert_eq!(Some(CellKind::Raw), marker("# %% [raw]"));
    assert_eq!(None, marker("# %%% not a cell"));
    assert_eq!(None, marker("x = 1 # %%"));
    assert_eq!(None, marker("# just a comment"));
}

#[test]
fn script_cells() {
    let text = Rope::from("import os\n\n#%%\nx = 1\n#%% [markdown]\n# hi\n");
    let ranges = cell_ranges(text.slice(..));
    assert_eq!(
        vec![
            CellRange {
                kind: CellKind::Code,
                marker_line: None,
                body: 0..2
            },
            CellRange {
                kind: CellKind::Code,
                marker_line: Some(2),
                body: 3..4
            },
            CellRange {
                kind: CellKind::Markdown,
                marker_line: Some(4),
                body: 5..6
            },
        ],
        ranges
    );
    let notebook = Notebook::script(text.slice(..));
    assert_eq!(3, notebook.cells().len());
    assert_eq!(Some(0), notebook.cell_at_line(text.slice(..), 1));
    assert_eq!(Some(1), notebook.cell_at_line(text.slice(..), 2));
    assert_eq!(Some(2), notebook.cell_at_line(text.slice(..), 5));
}

#[test]
fn new_notebook_cells_round_trip() {
    let json = r#"{"cells": [], "metadata": {}, "nbformat": 4, "nbformat_minor": 5}"#;
    let (text, mut notebook) = Notebook::parse(json).unwrap();
    assert_eq!("", text);
    let mut text = Rope::from(text);
    edit(
        &mut text,
        &mut notebook,
        0,
        0,
        "# %%\nprint(1)\n\n# %% [markdown]\n# *hi*\n",
    );
    let saved = notebook.serialize(&text);
    let (reopened, notebook) = Notebook::parse(&saved).unwrap();
    assert_eq!(text.to_string(), reopened);
    assert_eq!(2, notebook.cells().len());
    let json: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(Value::Null, json["cells"][0]["execution_count"]);
    assert_eq!(serde_json::json!([]), json["cells"][0]["outputs"]);
    assert!(json["cells"][1].get("outputs").is_none());
}
