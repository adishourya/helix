use std::io::Write;

use helix_term::application::Application;
use helix_view::doc;

use super::*;

const SAMPLE: &str = include_str!("../../../helix-view/src/notebook/sample.ipynb");

fn notebook_file(contents: &str) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new().suffix(".ipynb").tempfile()?;
    file.write_all(contents.as_bytes())?;
    Ok(file)
}

fn app(file: &tempfile::NamedTempFile) -> anyhow::Result<Application> {
    AppBuilder::new().with_file(file.path(), None).build()
}

fn saved_json(file: &tempfile::NamedTempFile) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(file.path()).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn opens_as_cells() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let app = app(&file)?;
    let doc = doc!(app.editor);
    assert!(doc
        .text()
        .to_string()
        .starts_with("# %% [markdown]\n# # Title\n"));
    assert_eq!(Some("python"), doc.language_name());
    assert_eq!(8, doc.notebook.as_ref().unwrap().cells().len());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_unchanged_writes_the_same_file() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    test_key_sequence(&mut app, Some(":w!<ret>"), None, false).await?;
    assert_eq!(SAMPLE, std::fs::read_to_string(file.path())?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_are_saved_with_outputs() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    // Add a line to the `import numpy` cell and a new cell after it.
    test_key_sequence(
        &mut app,
        Some("9ggOimport os<esc>4gg<esc>/x = np<ret>jo<ret># %%<ret>y = 2<esc>:w<ret>"),
        None,
        false,
    )
    .await?;

    let json = saved_json(&file);
    let cells = json["cells"].as_array().unwrap();
    assert_eq!(9, cells.len());
    assert_eq!(
        serde_json::json!([
            "import os\n",
            "import numpy as np\n",
            "x = np.arange(3)\n",
            "x"
        ]),
        cells[1]["source"]
    );
    assert_eq!("cell0001", cells[1]["id"]);
    assert_eq!(1, cells[1]["outputs"].as_array().unwrap().len());
    assert_eq!(serde_json::json!(["y = 2"]), cells[2]["source"]);
    assert_eq!(serde_json::json!([]), cells[2]["outputs"]);
    assert_eq!("cell0002", cells[3]["id"]);
    assert_eq!(json["metadata"], saved_json_metadata());
    Ok(())
}

fn saved_json_metadata() -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap()["metadata"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn reload_reads_the_notebook() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    let changed = SAMPLE.replace("print('hi')", "print('hello')");
    std::fs::write(file.path(), &changed)?;
    test_key_sequence(
        &mut app,
        Some(":reload<ret>"),
        Some(&|app| {
            let doc = doc!(app.editor);
            assert!(doc.text().to_string().contains("print('hello')"));
            assert!(!doc.text().to_string().contains('{'));
            assert_eq!(8, doc.notebook.as_ref().unwrap().cells().len());
        }),
        false,
    )
    .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn new_notebook_file() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("new.ipynb");
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    test_key_sequence(
        &mut app,
        Some("i# %%<ret>print(1)<esc>:w<ret>"),
        None,
        false,
    )
    .await?;
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    assert_eq!(4, json["nbformat"]);
    assert_eq!(serde_json::json!(["print(1)"]), json["cells"][0]["source"]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn disabled_opens_json() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut config = test_config();
    config.editor.notebook.enable = false;
    let app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;
    let doc = doc!(app.editor);
    assert_eq!(SAMPLE, doc.text().to_string());
    assert!(doc.notebook.is_none());
    Ok(())
}
