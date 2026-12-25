#[cfg(feature = "integration")]
mod test {
    mod helpers;

    use helix_core::{syntax::config::AutoPairConfig, Selection};
    use helix_term::config::Config;

    use indoc::indoc;

    use self::helpers::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn hello_world() -> anyhow::Result<()> {
        test(("#[\n|]#", "ihello world<esc>", "hello world#[|\n]#")).await?;
        Ok(())
    }

    mod auto_pairs;
    mod auto_reload;
    mod breadcrumbs;
    mod code_lens;
    mod command_line;
    mod commands;
    mod completion;
    mod diagnostic_card;
    mod explorer;
    mod fancy;
    mod folding;
    mod inline_diff;
    mod movement;
    mod notebook;
    #[cfg(unix)]
    mod notebook_kernel;
    mod palette;
    mod popups;
    mod quit_card;
    mod replace;
    mod scrollbar;
    mod separators;
    mod smooth_scroll;
    mod splits;
    mod sticky_scroll;
    mod touches;
}
