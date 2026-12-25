//! Nerd Font icons for the explorer, with their usual colors: by file name, then by extension.
//! Only glyphs below U+F0000 (in every Nerd Font, v2 and v3 alike).

/// An icon and its color (`0xRRGGBB`).
pub type Icon = (&'static str, u32);

const FOLDER: Icon = ("\u{f07b}", 0x7aa2f7);
const FOLDER_OPEN: Icon = ("\u{f07c}", 0x7aa2f7);
const FILE: Icon = ("\u{f15b}", 0x9aa0a6);

/// Whole file names.
const NAMES: &[(&str, Icon)] = &[
    ("Cargo.toml", ("\u{e7a8}", 0xdea584)),
    ("Cargo.lock", ("\u{e7a8}", 0x8c7b6b)),
    ("Makefile", ("\u{e779}", 0x6d8086)),
    ("Dockerfile", ("\u{e7b0}", 0x458ee6)),
    ("LICENSE", ("\u{f15c}", 0xd0bf41)),
    ("README.md", ("\u{f48a}", 0x42a5f5)),
    ("package.json", ("\u{e71e}", 0xe8274b)),
    ("pyproject.toml", ("\u{e606}", 0xffbc03)),
    ("uv.lock", ("\u{e606}", 0x8c7b6b)),
    (".gitignore", ("\u{e702}", 0xf54d27)),
    (".gitmodules", ("\u{e702}", 0xf54d27)),
    (".env", ("\u{f462}", 0xfaf743)),
    ("flake.nix", ("\u{f313}", 0x7ebae4)),
    ("justfile", ("\u{f0ad}", 0x6d8086)),
];

/// Extensions, without the dot, in lowercase.
const EXTENSIONS: &[(&str, Icon)] = &[
    ("rs", ("\u{e7a8}", 0xdea584)),
    ("py", ("\u{e606}", 0xffbc03)),
    ("pyi", ("\u{e606}", 0xffbc03)),
    ("ipynb", ("\u{e678}", 0xf57d01)),
    ("js", ("\u{e74e}", 0xcbcb41)),
    ("mjs", ("\u{e74e}", 0xcbcb41)),
    ("ts", ("\u{e628}", 0x519aba)),
    ("tsx", ("\u{e7ba}", 0x1354bf)),
    ("jsx", ("\u{e7ba}", 0x20c2e3)),
    ("go", ("\u{e627}", 0x00add8)),
    ("c", ("\u{e61e}", 0x599eff)),
    ("h", ("\u{f0fd}", 0xa074c4)),
    ("cpp", ("\u{e61d}", 0xf34b7d)),
    ("hpp", ("\u{f0fd}", 0xa074c4)),
    ("java", ("\u{e738}", 0xcc3e44)),
    ("kt", ("\u{e634}", 0x7f52ff)),
    ("swift", ("\u{e755}", 0xe37933)),
    ("rb", ("\u{e791}", 0x701516)),
    ("lua", ("\u{e620}", 0x51a0cf)),
    ("luau", ("\u{e620}", 0x00a2ff)),
    ("zig", ("\u{e6a9}", 0xf69a1b)),
    ("hs", ("\u{e61f}", 0xa074c4)),
    ("ex", ("\u{e62d}", 0xa074c4)),
    ("sh", ("\u{f489}", 0x4d5a5e)),
    ("bash", ("\u{f489}", 0x89e051)),
    ("zsh", ("\u{f489}", 0x89e051)),
    ("fish", ("\u{f489}", 0x4d5a5e)),
    ("nix", ("\u{f313}", 0x7ebae4)),
    ("toml", ("\u{e6b2}", 0x9c4221)),
    ("yaml", ("\u{e6a8}", 0x6d8086)),
    ("yml", ("\u{e6a8}", 0x6d8086)),
    ("json", ("\u{e60b}", 0xcbcb41)),
    ("jsonc", ("\u{e60b}", 0xcbcb41)),
    ("xml", ("\u{f121}", 0xe37933)),
    ("html", ("\u{e736}", 0xe44d26)),
    ("css", ("\u{e749}", 0x42a5f5)),
    ("scss", ("\u{e603}", 0xf55385)),
    ("md", ("\u{e73e}", 0xdddddd)),
    ("txt", ("\u{f15c}", 0x89e051)),
    ("csv", ("\u{e64a}", 0x89e051)),
    ("sql", ("\u{e706}", 0xdad8d8)),
    ("lock", ("\u{f023}", 0xbbbbbb)),
    ("png", ("\u{f1c5}", 0xa074c4)),
    ("jpg", ("\u{f1c5}", 0xa074c4)),
    ("jpeg", ("\u{f1c5}", 0xa074c4)),
    ("gif", ("\u{f1c5}", 0xa074c4)),
    ("svg", ("\u{f1c5}", 0xffb13b)),
    ("pdf", ("\u{f1c1}", 0xb30b00)),
    ("zip", ("\u{f410}", 0xeca517)),
    ("gz", ("\u{f410}", 0xeca517)),
    ("tar", ("\u{f410}", 0xeca517)),
    ("tex", ("\u{e69b}", 0x3d6117)),
    ("scm", ("\u{f121}", 0xeeeeee)),
    ("plm", ("\u{f15c}", 0x2ec4b6)),
    ("vim", ("\u{e62b}", 0x019833)),
    ("diff", ("\u{f440}", 0x41535b)),
    ("log", ("\u{f15c}", 0xdddddd)),
];

/// The icon of a file or folder named `name`.
pub fn icon(name: &str, is_dir: bool, expanded: bool) -> Icon {
    if is_dir {
        return if expanded { FOLDER_OPEN } else { FOLDER };
    }
    if let Some((_, icon)) = NAMES.iter().find(|(n, _)| *n == name) {
        return *icon;
    }
    let extension = name
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, extension)| extension.to_ascii_lowercase());
    extension
        .and_then(|extension| {
            EXTENSIONS
                .iter()
                .find(|(e, _)| *e == extension)
                .map(|(_, icon)| *icon)
        })
        .unwrap_or(FILE)
}

/// The color as a theme color.
pub fn color(icon: Icon) -> helix_view::graphics::Color {
    let rgb = icon.1;
    helix_view::graphics::Color::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn names_come_before_extensions() {
        assert_eq!(icon("Cargo.toml", false, false), NAMES[0].1);
        assert_eq!(icon("config.toml", false, false).0, "\u{e6b2}");
        assert_eq!(icon("shop.PY", false, false).0, "\u{e606}");
        // a dotfile has no extension
        assert_eq!(icon(".bashrc", false, false), FILE);
        assert_eq!(icon("notes", false, false), FILE);
        assert_eq!(icon("src", true, true), FOLDER_OPEN);
    }
}
