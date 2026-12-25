## Editor

- [`[editor]` Section](#editor-section)
- [`[editor.clipboard-provider]` Section](#editorclipboard-provider-section)
- [`[editor.statusline]` Section](#editorstatusline-section)
- [`[editor.lsp]` Section](#editorlsp-section)
- [`[editor.inline-blame]` Section](#editorinlineblame-section)
- [`[editor.cursor-shape]` Section](#editorcursor-shape-section)
- [`[editor.file-picker]` Section](#editorfile-picker-section)
- [`[editor.file-explorer]` Section](#editorfile-explorer-section)
- [`[editor.buffer-picker]` Section](#editorbuffer-picker-section)
- [`[editor.auto-pairs]` Section](#editorauto-pairs-section)
- [`[editor.auto-save]` Section](#editorauto-save-section)
- [`[editor.auto-reload]` Section](#editorauto-reload-section)
- [`[editor.smooth-scroll]` Section](#editorsmooth-scroll-section)
- [`[editor.notebook]` Section](#editornotebook-section)
- [`[editor.completion-menu]` Section](#editorcompletion-menu-section)
- [`[editor.popup]` Section](#editorpopup-section)
- [`[editor.search]` Section](#editorsearch-section)
- [`[editor.whitespace]` Section](#editorwhitespace-section)
- [`[editor.indent-guides]` Section](#editorindent-guides-section)
- [`[editor.gutters]` Section](#editorgutters-section)
  - [`[editor.gutters.line-numbers]` Section](#editorguttersline-numbers-section)
  - [`[editor.gutters.diagnostics]` Section](#editorguttersdiagnostics-section)
  - [`[editor.gutters.diff]` Section](#editorguttersdiff-section)
  - [`[editor.gutters.spacer]` Section](#editorguttersspacer-section)
  - [`[editor.gutters.code-action-hint]` Section](#editorgutterscode-action-hint-section)
  - [`[editor.gutters.fold]` Section](#editorguttersfold-section)
- [`[editor.soft-wrap]` Section](#editorsoft-wrap-section)
- [`[editor.smart-tab]` Section](#editorsmart-tab-section)
- [`[editor.inline-diagnostics]` Section](#editorinline-diagnostics-section)
- [`[editor.word-completion]` Section](#editorword-completion-section)
- [`[editor.workspace-trust]` Section](#editorworkspace-trust-section)

### `[editor]` Section

| Key | Description | Default |
|--|--|---------|
| `scrolloff` | Number of lines of padding around the edge of the screen when scrolling | `5` |
| `mouse` | Enable mouse mode | `true` |
| `mouse-yank-register` | Which register to use for mouse yanks. | `*` |
| `middle-click-paste` | Middle click paste support | `true` |
| `default-yank-register` | Default register used for yank/paste | `'"'` |
| `scroll-lines` | Number of lines to scroll per scroll wheel step | `3` |
| `shell` | Shell to use when running external commands | Unix: `["sh", "-c"]`<br/>Windows: `["cmd", "/C"]` |
| `line-number` | Line number display: `absolute` simply shows each line's number, while `relative` shows the distance from the current line. When unfocused or in insert mode, `relative` will still show absolute line numbers | `"absolute"` |
| `cursorline` | Highlight all lines with a cursor | `false` |
| `shade-comment-rows` | Give lines that are only a comment a background across the view: `ui.background.comment` in the theme, or a shade of `ui.background` | `true` |
| `cursorcolumn` | Highlight all columns with a cursor | `false` |
| `continue-comments` | if helix should automatically add a line comment token if you create a new line inside a comment. | `true` |
| `fold-marker` | The mark on folded lines in the `fold` gutter, one character one column wide (a space hides it). Overrides [`gutters.fold.folded`](#editorguttersfold-section) | `"›"` |
| `ghost-linenr-marker` | What the line-number gutter shows on rows without a line number: rows a line soft-wraps onto, rows inserted between lines (notebook output, code-lens run buttons, inline diagnostics) and the empty line after the file's last line break. One character, one column wide. Unset, the last line shows `~` and the others are blank | unset |
| `fold-line-count` | Shows how many lines a fold hides after its marker: `fn a() {⋯ 12}` | `false` |
| `gutters` | Gutters to display: Available are `diagnostics` and `diff` and `line-numbers` and `spacer` and `code-action-hint` and `fold` and `gutter-line` (a vertical line), note that `diagnostics` also includes other features like breakpoints, 1-width padding will be inserted if gutters is non-empty | `["diagnostics", "spacer", "line-numbers", "spacer", "diff"]` |
| `auto-completion` | Enable automatic pop up of auto-completion | `true` |
| `path-completion` | Enable filepath completion. Show files and directories if an existing path at the cursor was recognized, either absolute or relative to the current opened document or current working directory (if the buffer is not yet saved). Defaults to true. | `true` |
| `auto-format` | Enable automatic formatting on save[^3] | `true` |
| `idle-timeout` | Time in milliseconds since last keypress before idle timers trigger. | `250` |
| `completion-timeout` | Time in milliseconds after typing a word character before completions are shown, set to 5 for instant.  | `250` |
| `preview-completion-insert` | Whether to apply completion item instantly when selected | `true` |
| `completion-trigger-len` | The min-length of word under cursor to trigger autocompletion | `2` |
| `completion-replace` | Whether to make completions always replace the entire word and not just the part before the cursor | `false` |
| `auto-info` | Whether to display info boxes | `true` |
| `true-color` | Whether to override automatic detection of terminal truecolor support in the event of a false negative | `false` |
| `undercurl` | Whether to override automatic detection of terminal undercurl support in the event of a false negative | `false` |
| `rulers` | List of column positions at which to display the rulers. Can be overridden by language specific `rulers` in `languages.toml` file | `[]` |
| `bufferline` | Renders a line at the top of the editor displaying open buffers. Can be `always`, `never` or `multiple` (only shown if more than one buffer is in use) | `"never"` |
| `bufferline-tab-numbers` | With `bufferline-tabs`, puts each tab's number before its name, dimmed (`ui.bufferline.number`): the number [`:buffer-goto`](./generated/typable-cmd.md) takes | `false` |
| `bufferline-tabs` | Draws the bufferline's buffers as tabs sharing its width, names centred, `●` on unsaved ones. With more tabs than fit (14 columns each), the ones around the current buffer show, with `‹`/`›` at the ends. Click a tab to switch to it. Inactive tabs are styled `ui.bufferline`, the current one `ui.bufferline.active`: giving it the editor's background makes it read as the open tab, and the bufferline's underline (`separators.bufferline`) leaves it out | `false` |
| `fps` | Maximum frames per second for animations (see [`smooth-scroll`](#editorsmooth-scroll-section)) and redraws triggered in the background, such as by language servers. Redraws in response to keypresses are always immediate. Set it to your monitor's refresh rate: frames beyond it are never shown | `60` |
| `scrollbar` | Renders a scrollbar in the last column of each view. Click or drag it with the mouse to scroll. Diagnostics are marked on it in the color of their severity (theme scopes `ui.scrollbar.error`, `.warning`, `.info`, `.hint`, falling back to `error`, `warning`, ...) | `false` |
| `breadcrumbs` | Renders a line at the top of each view showing the file and the symbols (modules, classes, functions, ...) enclosing the cursor, using the language's `tags.scm` query | `false` |
| `color-modes` | Whether to color the mode indicator with different colors depending on the mode itself | `false` |
| `text-width` | Maximum line length. Used for the `:reflow` command and soft-wrapping if `soft-wrap.wrap-at-text-width` is set | `80` |
| `workspace-lsp-roots` | Directories relative to the workspace root that are treated as LSP roots. Should only be set in `.helix/config.toml` | `[]` |
| `default-line-ending` | The line ending to use for new documents. Can be `native`, `lf`, `crlf`, `ff`, `cr` or `nel`. `native` uses the platform's native line ending (`crlf` on Windows, otherwise `lf`). | `"native"` |
| `insert-final-newline` | Whether to automatically insert a trailing line-ending on write if missing | `true` |
| `fancy` | A look made for modern terminals (ghostty, kitty, dinoterm), see [below](#fancy) | `false` |
| `inline-diff` | Show git hunks in the text: removed lines as rows on a red background above where they were, added and changed lines on a green one. `space v d` toggles it | `false` |
| `confirm-quit` | Ask in a card before helix quits (the last `:q`, `:qa`, `:wq` …), listing unsaved buffers and running kernels. The `!` forms never ask | `true` |
| `atomic-save` | Whether to use atomic operations to write documents to disk. This prevents data loss if the editor is interrupted while writing the file, but may confuse some file watching/hot reloading programs. | `true` |
| `trim-final-newlines` | Whether to automatically remove line-endings after the final one on write | `false` |
| `trim-trailing-whitespace` | Whether to automatically remove whitespace preceding line endings on write | `false` |
| `popup-border` | Draw border around `popup`, `menu`, `all`, or `none` | `"none"` |
| `indent-heuristic` | How the indentation for a newly inserted line is computed: `simple` just copies the indentation level from the previous line, `tree-sitter` computes the indentation based on the syntax tree and `hybrid` combines both approaches. If the chosen heuristic is not available, a different one will be used as a fallback (the fallback order being `hybrid` -> `tree-sitter` -> `simple`). | `"hybrid"` |
| `jump-label-alphabet` | The characters that are used to generate two character jump labels. Characters at the start of the alphabet are used first. | `"abcdefghijklmnopqrstuvwxyz"` |
| `enable-diagnostics` | Whether to show diagnostics, such as inline diagnostics and overlay diagnostics | `true` |
| `enable-diagnostics-messages` | Whether to show the messages of diagnostics (inline, end-of-line and overlay). When `false`, diagnostics are still underlined and marked in the gutter and scrollbar, e.g. to toggle the messages with `:toggle enable-diagnostics-messages` | `true` |
| `end-of-line-diagnostics` | Minimum severity of diagnostics to render at the end of the line. Set to `disable` to disable entirely. Refer to the setting about `inline-diagnostics` for more details | `"hint"` |
| `clipboard-provider` | Which API to use for clipboard interaction. One of `pasteboard` (MacOS), `wayland`, `x-clip`, `x-sel`, `win32-yank`, `termux`, `tmux`, `windows`, `termcode`, `none`, or a custom command set. | Platform and environment specific. |
| `editor-config` | Whether to read settings from [EditorConfig](https://editorconfig.org) files | `true` |
| `rainbow-brackets` | Whether to render rainbow colors for matching brackets. Requires tree-sitter `rainbows.scm` queries for the language. | `false` |
| `kitty-keyboard-protocol` | Whether to enable Kitty Keyboard Protocol. Can be `enabled`, `disabled` or `auto` | `"auto"` |

[^3]: In most cases, you also need to enable the `auto-format` setting under `languages.toml`. You can find the reasoning [here](https://github.com/helix-editor/helix/discussions/9043#discussioncomment-7811497).

### Fancy

With `fancy = true`, helix looks more like a GUI editor in a terminal that draws block
characters exactly (ghostty, kitty, dinoterm and most modern ones):

- Popups, menus, completion and its docs, and pickers are borderless cards: a panel a step
  lighter than the editor (darker in a light theme), with half a row of padding above and below
  drawn with half blocks, and a soft shadow (see [`editor.popup`](#editorpopup-section)).
- Every prompt (`:`, search, rename, pipe and the rest) opens in a palette at the top center: the
  input on top, the completions in a column below it, each command with what it does, and the
  doc of the command being typed at the bottom. The statusline stays in view.
- The key info box (after `space`, `g` and other prefixes) is a card at the bottom right: the
  keys pressed so far as key caps in its title, then each key and what it does, keys that lead
  to more keys marked with `+`, in columns when there are many.
- Hover, signature help and completion docs show code blocks on a tinted band, headings in bold
  with a rule under the big ones, and a rule between a signature and its docs.

The theme can set `ui.popup.card` (the cards), `ui.popup.rule` (thin rules in them) and
`ui.keycap` (key caps); each is worked out from the theme otherwise.

```toml
[editor]
fancy = true
```

### `[editor.clipboard-provider]` Section

Helix can be configured either to use a builtin clipboard configuration or to use
a provided command.

For instance, setting it to use OSC 52 termcodes, the configuration would be:
```toml
[editor]
clipboard-provider = "termcode"
```

Alternatively, Helix can be configured to use arbitrary commands for clipboard integration:

```toml
[editor.clipboard-provider.custom]
yank = { command = "cat",  args = ["test.txt"] }
paste = { command = "tee",  args = ["test.txt"] }
primary-yank = { command = "cat",  args = ["test-primary.txt"] } # optional
primary-paste = { command = "tee",  args = ["test-primary.txt"] } # optional
```

For custom commands the contents of the yank/paste is communicated over stdin/stdout.

### `[editor.statusline]` Section

Allows configuring the statusline at the bottom of the editor.

The configuration distinguishes between three areas of the status line:

`[ ... ... LEFT ... ... | ... ... ... CENTER ... ... ... | ... ... RIGHT ... ... ]`

Statusline elements can be defined as follows:

```toml
[editor.statusline]
left = ["mode", "spinner"]
center = ["file-name"]
right = ["diagnostics", "selections", "position", "file-encoding", "file-line-ending", "file-type"]
separator = "│"
mode.normal = "NORMAL"
mode.insert = "INSERT"
mode.select = "SELECT"
diagnostics = ["warning", "error"]
workspace-diagnostics = ["warning", "error"]
```
The `[editor.statusline]` key takes the following sub-keys:

| Key           | Description | Default |
| ---           | ---         | ---     |
| `left`        | A list of elements aligned to the left of the statusline | `["mode", "spinner", "file-name", "read-only-indicator", "file-modification-indicator"]` |
| `center`      | A list of elements aligned to the middle of the statusline | `[]` |
| `right`       | A list of elements aligned to the right of the statusline | `["diagnostics", "selections", "register", "position", "file-encoding"]` |
| `separator`   | The character used to separate elements in the statusline | `"│"` |
| `mode.normal` | The text shown in the `mode` element for normal mode | `"NOR"` |
| `mode.insert` | The text shown in the `mode` element for insert mode | `"INS"` |
| `mode.select` | The text shown in the `mode` element for select mode | `"SEL"` |
| `merge-with-commandline` | If set, the command line and statusline will merge into a single line. Status text will replace the statusline briefly | `false` |
| `diagnostics` | A list of severities which are displayed for the current buffer | `["warning", "error"]` |
| `workspace-diagnostics` | A list of severities which are displayed for the workspace | `["warning", "error"]` |

The following statusline elements can be configured:

| Key    | Description |
| ------ | ----------- |
| `mode` | The current editor mode (`mode.normal`/`mode.insert`/`mode.select`) |
| `spinner` | A progress spinner indicating LSP activity |
| `file-name` | The path/name of the opened file |
| `file-absolute-path` | The absolute path/name of the opened file |
| `file-base-name` | The basename of the opened file |
| `current-working-directory` | The current working directory  |
| `file-modification-indicator` | The indicator to show whether the file is modified (a `[+]` appears when there are unsaved changes) |
| `file-encoding` | The encoding of the opened file if it differs from UTF-8 |
| `file-line-ending` | The file line endings (CRLF or LF) |
| `file-indent-style` | The file indentation style |
| `read-only-indicator` | An indicator that shows `[readonly]` when a file cannot be written |
| `total-line-numbers` | The total line numbers of the opened file |
| `file-type` | The type of the opened file |
| `diagnostics` | The number of warnings and/or errors |
| `workspace-diagnostics` | The number of warnings and/or errors on workspace |
| `selections` | The primary selection index out of the number of active selections |
| `primary-selection-length` | The number of characters currently in primary selection |
| `position` | The cursor position |
| `position-percentage` | The cursor position as a percentage of the total number of lines |
| `separator` | The string defined in `editor.statusline.separator` (defaults to `"│"`) |
| `spacer` | Inserts a space between elements (multiple/contiguous spacers may be specified) |
| `version-control` | The current branch name or detached commit hash of the opened workspace |
| `register` | The current selected register |
| `code-action-hint` | Indicator for when code actions are available |

### `[editor.lsp]` Section

| Key                   | Description                                                 | Default |
| ---                   | -----------                                                 | ------- |
| `enable`              | Enables LSP integration. Setting to false will completely disable language servers regardless of language settings.| `true` |
| `display-messages`    | Display LSP `window/showMessage` messages below statusline[^1] | `true` |
| `display-progress-messages` | Display LSP progress messages below statusline[^1]    | `false` |
| `auto-signature-help` | Enable automatic popup of signature help (parameter hints)  | `true`  |
| `auto-document-highlight` | Automatically highlight symbol references at the cursor | `false` |
| `display-inlay-hints` | Display inlay hints[^2]                                     | `false` |
| `inlay-hints-length-limit` | Maximum displayed length (non-zero number) of inlay hints | Unset by default  |
| `display-color-swatches` | Show color swatches next to colors | `true` |
| `display-signature-help-docs` | Display docs under signature help popup             | `true`  |
| `snippets`      | Enables snippet completions. Requires a server restart (`:lsp-restart`) to take effect after `:config-reload`/`:set`. | `true`  |
| `goto-reference-include-declaration` | Include declaration in the goto references popup. | `true`  |
| `mouse-hover` | Show the hover popup when the mouse rests on a symbol | `true` |
| `mouse-hover-delay` | How long the mouse has to rest before the hover popup shows, in milliseconds | `500` |

[^1]: By default, a progress spinner is shown in the statusline beside the file path.

[^2]: You may also have to activate them in the language server config for them to appear, not just in Helix. Inlay hints in Helix are still being improved on and may be a little bit laggy/janky under some circumstances. Please report any bugs you see so we can fix them!

### `[editor.inline-blame]` Section

Inline blame is virtual text that appears at the end of a line, displaying information about the most recent commit that affected this line.

| Key     | Description                                | Default |
| ------- | ------------------------------------------ | ------- |
| `show` | When to show inline blame | `"never"` |
| `auto-fetch` | Automatically fetch blame information in the background | `false` |
| `format` | Inline blame message format | `"{author}, {time-ago} • {title} • {commit}"` |

`show` can be one of the following:
- `"all-lines"`: Inline blame is on every line.
- `"cursor-line"`: Inline blame is only on the line of the primary cursor.
- `"hidden"`: Inline blame is hidden.

With `auto-fetch` set to `false`, blame for the current file is fetched only when explicitly requested, such as when using `space + B` to display the blame for the line of the cursor. There may be a little delay when loading the blame.

When `auto-fetch` is set to `true`, blame for the file is fetched in the background; this will have no effect on performance, but will use a little bit extra resources in the background. Directly requesting the blame with `space + B` will be instant. Inline blame will show as soon as the blame is available when loading new files.

When opening new files, even with `show` set to `"all-lines"` or `"cursor-line"`, the inline blame won't show. It needs to be fetched first in order to become available, which can be triggered manually with `space + B`.

#### `format`

Change the `format` string to customize the blame message displayed. Variables are text placeholders wrapped in curly braces: `{variable}`. The following variables are available:

- `author`: The author of the commit
- `date`: When the commit was made
- `time-ago`: How long ago the commit was made
- `title`: The title of the commit
- `body`: The body of the commit
- `commit`: The short hex SHA1 hash of the commit
- `email`: The email of the author of the commit

### `[editor.cursor-shape]` Section

Defines the shape of cursor in each mode.
Valid values for these options are `block`, `bar`, `underline`, or `hidden`.

> 💡 Due to limitations of the terminal environment, only the primary cursor can
> change shape.

| Key      | Description                                | Default   |
| ---      | -----------                                | -------   |
| `normal` | Cursor shape in [normal mode][normal mode] | `"block"` |
| `insert` | Cursor shape in [insert mode][insert mode] | `"block"` |
| `select` | Cursor shape in [select mode][select mode] | `"block"` |

Helix paints block cursors itself, in the theme's `ui.cursor` colors. With `editor.terminal-block-cursor = true`
(default `false`) the terminal draws the primary one, in the terminal's cursor color, as it does bars and underlines:
for terminals that animate their cursor. It's not shown while a prompt or picker has the cursor.

[normal mode]: ./keymap.md#normal-mode
[insert mode]: ./keymap.md#insert-mode
[select mode]: ./keymap.md#select--extend-mode

### `[editor.file-picker]` Section

Set options for file picker and global search. Ignoring a file means it is
not visible in the Helix file picker and global search.

All git related options are only enabled in a git repository.

| Key | Description | Default |
|--|--|---------|
|`hidden` | Enables ignoring hidden files | `true`
|`follow-symlinks` | Follow symlinks instead of ignoring them | `true`
|`deduplicate-links` | Ignore symlinks that point at files already shown in the picker | `true`
|`parents` | Enables reading ignore files from parent directories | `true`
|`ignore` | Enables reading `.ignore` files | `true`
|`git-ignore` | Enables reading `.gitignore` files | `true`
|`git-global` | Enables reading global `.gitignore`, whose path is specified in git's config: `core.excludesfile` option | `true`
|`git-exclude` | Enables reading `.git/info/exclude` files | `true`
|`max-depth` | Set with an integer value for maximum depth to recurse | Unset by default

Ignore files can be placed locally as `.ignore` or put in your home directory as `~/.ignore`. They support the usual ignore and negative ignore (unignore) rules used in `.gitignore` files.

Additionally, you can use Helix-specific ignore files by creating a local `.helix/ignore` file in the current workspace or a global `ignore` file located in your Helix config directory:
- Linux and Mac: `~/.config/helix/ignore`
- Windows: `%AppData%\helix\ignore`

Example:

```ini
# unignore in file picker and global search
!.github/
!.gitignore
!.gitattributes
```

### `[editor.file-explorer]` Section

In addition to the options for the file picker and global search, a similar set of options is presented to configure the file explorer separately. However, unlike the file picker, the defaults are set to avoid ignoring most files.

Note that the ignore files consulted by the file explorer when `ignore` is set to true are the same ones used by the file picker, including the aforementioned Helix-specific ignore files.


| Key | Description | Default |
|--|--|---------|
|`hidden` | Enables ignoring hidden files | `false`
|`follow-symlinks` | Follow symlinks instead of ignoring them | `false`
|`parents` | Enables reading ignore files from parent directories | `false`
|`ignore` | Enables reading `.ignore` files | `false`
|`git-ignore` | Enables reading `.gitignore` files | `false`
|`git-global` | Enables reading global `.gitignore`, whose path is specified in git's config: `core.excludesfile` option | `false`
|`git-exclude` | Enables reading `.git/info/exclude` files | `false`
|`flatten-dirs` | Enables flattening single child directories | `true`

### `[editor.explorer]` Section

The file explorer sidebar, opened with `space e` (the file explorer picker is on `space E`), is
[yazi](https://yazi-rs.github.io) running in a terminal inside helix. It follows the file in the
first split (the top left one; the only one when there's one): it starts on that file, and shows
it again whenever that split's buffer changes. It sits beside the views, on the left or the
right, between the bufferline and the statusline: both run past it to the screen's edge, and
on the right the scrollbar of the views beside it is at the screen's edge too, past yazi. It
isn't a split or a buffer: it never shows in the bufferline, there's only ever one, and it goes
when the last view closes.

It is the yazi that comes with helix, at the version helix pins: `cargo xtask yazi` builds it
and installs it in helix's data folder (`~/.local/share/helix/yazi/bin` on Linux), and helix
always runs that one. If it isn't there, helix uses the `yazi` on `PATH` and says so. Your own
yazi config (`~/.config/yazi`) applies, plugins included, and so do the shapes of your
`theme.toml` (pills, separators, icons), but its colors come from the helix theme:
`ui.menu.selected` for the file under yazi's cursor, `ui.statusline.normal`/`.select`/`.insert`
for its mode, `ui.window` for its borders, `diff.plus`/`diff.minus` for copied and cut files,
`ui.text.directory` (else `type`) for folders. Changing the helix theme restarts yazi in the new
colors. While the editor has the keys, the file under yazi's cursor isn't highlighted. Pictures
aren't previewed.

```toml
[editor.explorer]
position = "right"
width = 36
```

| Key | Description | Default |
|--|--|---------|
| `position` | `"left"` or `"right"` of the views | `"left"` |
| `width` | Its width in columns, at most half the screen | `32` |
| `command` | Another program to run instead, with its arguments; the folder is added at the end | `[]` (helix's yazi) |
| `open-on-startup` | Open it when helix starts; the keys stay with the files | `false` |

When the explorer has the keys (after `space e`, a click in it, or `C-w h`/`C-w l` from the
split next to it), they all go to yazi, except:

| Key | Action |
|--|--|
| `Esc` | Give the keys back to the editor. While yazi asks for something (a rename, a search, a filter), `Esc` is yazi's and cancels it |
| `C-w` | Give the keys back to the editor, and start a window command (`C-w l` moves to the split beside it) |

Opening a file in yazi (`Enter` or `o` on a text file, as yazi opens files with `$EDITOR`) opens
it in helix, in the view beside the sidebar, and gives the keys back. `q` in yazi closes the
sidebar; the next `space e` starts on the first split's file again (or where yazi was, when
that split has no file). A click in the views also gives them the
keys.

### `[editor.buffer-picker]` Section

Set options for buffer picker.

| Key | Description | Default |
|--|--|---------|
|`start-position` | Controls behavior for which buffer is initially selected | `current` |

Example

```toml
[editor.buffer-picker]
start-position = "previous"
```

### `[editor.auto-pairs]` Section

Enables automatic insertion of pairs to parentheses, brackets, etc. Can be a
simple boolean value, or a specific mapping of pairs of single characters.

To disable auto-pairs altogether, set `auto-pairs` to `false`:

```toml
[editor]
auto-pairs = false # defaults to `true`
```

The default pairs are <code>(){}[]''""``</code>, but these can be customized by
setting `auto-pairs` to a TOML table:

```toml
[editor.auto-pairs]
'(' = ')'
'{' = '}'
'[' = ']'
'"' = '"'
'`' = '`'
'<' = '>'
```

Additionally, this setting can be used in a language config. Unless
the editor setting is `false`, this will override the editor config in
documents with this language.

Example `languages.toml` that adds `<>` and removes `''`

```toml
[[language]]
name = "rust"

[language.auto-pairs]
'(' = ')'
'{' = '}'
'[' = ']'
'"' = '"'
'`' = '`'
'<' = '>'
```

### `[editor.auto-save]` Section

Control auto save behavior.

| Key | Description | Default |
|--|--|---------|
| `focus-lost` | Enable automatic saving on the focus moving away from Helix. Requires [focus event support](https://github.com/helix-editor/helix/wiki/Terminal-Support) from your terminal | `false` |
| `after-delay.enable` | Enable automatic saving after `auto-save.after-delay.timeout` milliseconds have passed since last edit. | `false` |
| `after-delay.timeout` | Time in milliseconds since last edit before auto save timer triggers. | `3000` |

### `[editor.auto-reload]` Section

Reload buffers whose files were changed on disk by an external process (e.g. `git checkout`, a formatter or another tool). By default buffers with unsaved changes are not reloaded; a warning is shown instead. The same checks also refresh the diff gutter and branch name when the repository's HEAD, branch or index changes (e.g. after a `git commit` or `git checkout` in another terminal). Each check costs a few `stat` calls per open file.

With `watch` enabled, the operating system reports changes in the directories of open files (and of their git repositories), so changes are picked up within milliseconds. Periodic checks remain as a fallback, e.g. for network file systems that don't report changes.

| Key | Description | Default |
|--|--|---------|
| `focus-gained` | Check for external changes when the terminal regains focus. Requires [focus event support](https://github.com/helix-editor/helix/wiki/Terminal-Support) from your terminal | `true` |
| `interval` | Time in milliseconds between periodic checks for external changes. Set to `0` to disable periodic checks. | `1000` |
| `watch` | Get notified by the operating system about changes to open files instead of waiting for the next periodic check | `true` |
| `reload-unsaved` | Also reload buffers with unsaved changes. The unsaved changes stay in the undo history, so `u` brings them back. The buffer being edited in insert mode is reloaded when leaving insert mode | `false` |

### `[editor.smooth-scroll]` Section

Animate the view when it jumps by more than one line, e.g. when paging with `Ctrl-d`, jumping with `gg`/`G`, searching with `n` or going to a definition. Since the terminal draws whole lines, the view moves whole lines per frame, slowing down towards the end (easing out gently, so no frame moves much more than the others). Jumps of more than three screens only animate the last screen. The frame rate is set by [`fps`](#editor-section).

| Key | Description | Default |
|--|--|---------|
| `enable` | Whether to animate view jumps | `false` |
| `duration` | Length of the animation of half a view, in milliseconds. Shorter jumps take less time and longer ones more, with the square root of the distance (from 60% to 160% of it) | `150` |

```toml
[editor]
fps = 120

[editor.smooth-scroll]
enable = true
duration = 150
```

In a terminal that can slide what a program scrolled (such as runeterm), helix tells the terminal which part of the screen scrolled and by how many lines (`OSC 7701`), and the terminal slides it pixel by pixel over the same `duration`, at the display's refresh rate. helix then draws the target position at once instead of stepping through lines. Terminals are asked for this support once helix has taken over the screen (`CSI ? 7701 $ p`), and their answer is taken whenever it comes, also from behind a multiplexer that answers the other queries itself; others keep the line-by-line animation.

### `[editor.notebook]` Section

Jupyter notebooks (`.ipynb`) are edited as scripts in the "percent" format, where every cell starts with a `# %%` line and markdown and raw cells are commented out:

```python
# %% [markdown]
# # Title

# %%
import numpy as np
```

Saving writes the notebook back as JSON, formatted like Jupyter does, keeping cell ids, metadata and outputs. Cells are added by typing a new `# %%` line and removed by deleting theirs.

Outputs are shown below their cell, dimmed once the cell was changed since they were produced. Images are drawn with the kitty graphics protocol's Unicode placeholders, which kitty and Ghostty support, so they scroll like text.

`# %%` (or `#%%`) lines are drawn as a rule ending in the cell's execution count, in notebooks as well as in scripts of languages with `#` comments. The `goto_next_cell` and `goto_prev_cell` commands move between cells; they have no default keys.

Cells run in an IPython kernel that is started for each document when a cell is first run, in the document's directory. The Python running it needs `ipykernel` (e.g. `uv add --dev ipykernel`), which brings `jupyter_client`, used to talk to the kernel. Outputs appear while cells run; `[*]` marks queued and running cells. An error stops the cells queued after it. Scripts with `# %%` cells can be run too, but their outputs aren't saved. The kernel is shut down when its document is closed.

| Command | Typable command | Description |
|--|--|--|
| `notebook_run_cell` | `:run-cell` | Run the cell under the cursor |
| `notebook_run_cell_and_next` | | Run the cell and move to the next one, adding one at the end if needed |
| `notebook_run_all` | `:run-all-cells` | Run all cells |
| `notebook_run_above` | | Run the cells above the current one |
| `notebook_interrupt` | `:kernel-interrupt` | Interrupt the running cell |
| `notebook_restart` | `:kernel-restart` | Restart the kernel |
| | `:kernel-shutdown` | Shut down the kernel |
| `notebook_clear_outputs` | `:clear-outputs` | Clear all outputs |

None of these have default keys. For example:

```toml
[keys.normal.space.n]
r = "notebook_run_cell"
n = "notebook_run_cell_and_next"
a = "notebook_run_all"
i = "notebook_interrupt"
k = "notebook_restart"
```

| Key | Description | Default |
|--|--|---------|
| `enable` | Open `.ipynb` files as cells rather than as JSON | `true` |
| `max-output-lines` | Maximum number of lines shown for each output; tracebacks keep their last lines | `20` |
| `images` | Show PNG outputs (e.g. plots) as images: `auto` (in kitty and Ghostty, outside tmux), `always` or `never`. Otherwise their text is shown | `"auto"` |
| `max-image-rows` | Maximum height of images in lines; images are also shrunk to fit the view's width | `20` |
| `latex` | When images are shown, render LaTeX outputs (e.g. `display(Math(...))`, sympy) as images with [`typst`](https://typst.app) and its mitex package, which `typst` downloads on first use. Rendering happens in the background, one formula at a time, with the text shown meanwhile; results are cached in Helix's cache directory. Without `typst` the text is shown | `true` |
| `shade-outputs` | Give the rows of cell outputs a background and their text a color: `ui.notebook.output.background` in the theme, or a shade of `ui.background` | `true` |
| `latex-scale` | Size of rendered LaTeX relative to the terminal's font size, which is estimated from the cell height: raise it if formulas look smaller than your text (e.g. with a taller line height), lower it if they look larger | `1.0` |
| `python` | The Python to run kernels with. `auto` uses the closest `.venv` in the notebook's directory or above, then `$VIRTUAL_ENV`, then `python3`. Other values are a command, split at whitespace | `"auto"` |

### `[editor.completion-menu]` Section

How the completion menu looks and which keys drive it. Each row shows an icon for the kind
of item, its label with the typed characters highlighted, and its type or signature.

| Key | Description | Default |
| --- | ----------- | ------- |
| `keys` | `helix`: nothing is highlighted until <kbd>Tab</kbd>/<kbd>Ctrl-n</kbd>, which insert the item, and typing on accepts it. `vscode`: the first item is highlighted as soon as the menu opens; <kbd>Enter</kbd> accepts it (or inserts a newline if the word is already typed out), and <kbd>Tab</kbd>/<kbd>Shift-Tab</kbd>/<kbd>Down</kbd>/<kbd>Up</kbd>/<kbd>Ctrl-n</kbd>/<kbd>Ctrl-p</kbd> move the highlight without inserting | `"helix"` |
| `icons` | `nerd-font` (needs a [Nerd Font](https://www.nerdfonts.com)), `letters`, or `none` (the kind is written after the label instead) | `"letters"` |
| `ghost-text` | Show the rest of the highlighted item (or of the best match) after the cursor, in the style of `ui.virtual.completion-preview`. Only at the end of a line | `true` |
| `detail` | Show the type or signature of items after their label | `true` |
| `max-width` | Maximum width of the menu | `60` |

### `[editor.code-lens]` Section

Code lenses are actions shown on a line of their own above the code they are about: `▶ Run`
above a script's main block or a test ([runnables](./languages.md#runnables)), and those of
language servers, like rust-analyzer's `▶︎ Run Test` and `3 implementations`. Run the one of the
cursor's line with `Space` `l` (choosing among several), or click it.

Commands run in the `[run]` buffer, which opens in a split below and gets the output as it
comes, then the exit status; a new run stops the previous one. Programs that read their input
need a terminal: set `terminal`.

| Key | Description | Default |
| --- | --- | --- |
| `enable` | Show code lenses | `true` |
| `lsp` | Also show the language servers' lenses (not only runnables) | `true` |
| `terminal` | Run commands in a terminal instead: the program and arguments the shell and command are added to, like `["tmux", "split-window", "-h"]` or `["ghostty", "-e"]` | `[]` |

Lenses are asked for when a file opens, when a language server asks for it, and once typing
pauses after an edit. Their style is `ui.virtual.code-lens`.

### `[editor.separators]` Section

| Key | Description | Default |
| --- | --- | --- |
| `bufferline` | Underline the bufferline, when it is shown, to set it off from the views without taking a row. Style `ui.bufferline.separator` (its foreground is the line's colour; terminals without coloured underlines draw it in the text colour) | `false` |

For a line between the gutter and the text, put `gutter-line` in the [gutter layout](#editorgutters-section):
`gutters = ["diff", "line-numbers", "gutter-line", "spacer"]`. It runs the whole height of the
view, in `ui.gutter.separator`. Both styles fall back to `ui.window`, the borders between splits.

### `[editor.sticky-scroll]` Section

Keeps the first lines of the definitions (functions, classes, `impl` blocks, ...) that enclose
the top of a view pinned over its first rows while you scroll, with their line numbers. Click
one to go to it. They come from the language's `tags.scm` query; in languages without one, any
block spanning several lines counts. Lines are never pinned over the cursor.

| Key | Description | Default |
| --- | --- | --- |
| `enable` | Pin enclosing definitions at the top of views | `true` |
| `max-lines` | The most lines pinned at once (never more than a quarter of the view) | `3` |

Their background is `ui.sticky-scroll` in the theme, otherwise the editor background a little
lighter.

### `[editor.popup]` Section

The look of popups (hover, signature help, completion and code actions), pickers and the box
that lists the keys of a mode.

| Key | Description | Default |
| --- | ----------- | ------- |
| `shadow` | Draw a drop shadow to the right of and below them, in the theme's `ui.popup.shadow` style, or otherwise by darkening what is under it | `true` |
| `selection-accent` | Mark the selected row of menus and pickers with a bar across the whole row and a `▌` at its left edge, in the color of `ui.menu.selected.accent` (otherwise of the primary cursor) | `true` |

### `[editor.search]` Section

Search specific options.

| Key | Description | Default |
|--|--|---------|
| `smart-case` | Enable smart case regex searching (case-insensitive unless pattern contains upper case characters) | `true` |
| `wrap-around`| Whether the search should wrap after depleting the matches | `true` |
| `highlight-all` | Highlight every match of the last search on screen, in the style of `ui.highlight.search` (otherwise `ui.selection`), until the selection is collapsed (`;`) or the document changes | `true` |

### `[editor.whitespace]` Section

Options for rendering whitespace with visible characters. Use `:set whitespace.render all` to temporarily enable visible whitespace.

| Key | Description | Default |
|-----|-------------|---------|
| `render` | Whether to render whitespace. May either be `all` or `none`, or a table with sub-keys `space`, `nbsp`, `nnbsp`, `tab`, `newline` and `trailing`. `trailing` renders whitespace at the end of lines (except on the line being edited in insert mode) using the `ui.virtual.trailing-whitespace` theme scope, independently of the other keys | `"none"` |
| `characters` | Literal characters to use when rendering whitespace. Sub-keys may be any of `tab`, `space`, `nbsp`, `nnbsp`, `newline` or `tabpad` | See example below |

Example

```toml
[editor.whitespace]
render = "all"
# or control each character
[editor.whitespace.render]
space = "all"
tab = "all"
nbsp = "none"
nnbsp = "none"
newline = "none"
trailing = "all" # highlight trailing whitespace even when other whitespace is hidden

[editor.whitespace.characters]
space = "·"
nbsp = "⍽"
nnbsp = "␣"
tab = "→"
newline = "⏎"
tabpad = "·" # Tabs will look like "→···" (depending on tab width)
```

### `[editor.indent-guides]` Section

Options for rendering vertical indent guides.

| Key           | Description                                             | Default |
| ---           | ---                                                     | ---     |
| `render`      | Whether to render indent guides                         | `false` |
| `character`   | Literal character to use for rendering the indent guide | `"│"`   |
| `skip-levels` | Number of indent levels to skip                         | `0`     |
| `rainbow`     | Whether to render indent guides in rainbow colors       | `false` |
| `highlight-scope` | Emphasise the guide of the block the cursor is in (found by indentation), in `ui.virtual.indent-guide.active`, or the full bracket colour of its level with `rainbow` | `true` |

Example:

```toml
[editor.indent-guides]
render = true
character = "╎" # Some characters that work well: "▏", "┆", "┊", "⸽"
skip-levels = 1
rainbow = true
```

### `[editor.gutters]` Section

For simplicity, `editor.gutters` accepts an array of gutter types, which will
use default settings for all gutter components.

```toml
[editor]
gutters = ["diff", "diagnostics", "line-numbers", "spacer"]
```

To customize the behavior of gutters, the `[editor.gutters]` section must
be used. This section contains top level settings, as well as settings for
specific gutter components as subsections.

| Key      | Description                    | Default                                                       |
| ---      | ---                            | ---                                                           |
| `layout` | A vector of gutters to display | `["diagnostics", "spacer", "line-numbers", "spacer", "diff"]` |

Example:

```toml
[editor.gutters]
layout = ["diff", "diagnostics", "line-numbers", "spacer"]
```

#### `[editor.gutters.line-numbers]` Section

Options for the line number gutter

| Key         | Description                             | Default |
| ---         | ---                                     | ---     |
| `min-width` | The minimum number of characters to use | `3`     |
| `current`   | How the cursor's line number is drawn: `plain`, or `boxed`: in a filled box, the colour of `ui.linenr.selected` behind the number and the editor's background in front (one digit and a pad make a square) | `"plain"` |
| `mode-tint` | Colours the cursor's line number (or its box) by mode in insert and select mode: `ui.linenr.selected.insert` / `.select`, else the background of `ui.statusline.insert` / `.select` | `false` |

Example:

```toml
[editor.gutters.line-numbers]
min-width = 1
current = "boxed"
mode-tint = true
```

#### `[editor.gutters.diagnostics]` Section

Currently unused

#### `[editor.gutters.diff]` Section

The `diff` gutter option displays colored bars indicating whether a `git` diff represents that a line was added, removed or changed.
These colors are controlled by the theme attributes `diff.plus`, `diff.minus` and `diff.delta`.

Other diff providers will eventually be supported by a future plugin system.

There are currently no options for this section.

#### `[editor.gutters.spacer]` Section

Currently unused

#### `[editor.gutters.code-action-hint]` Section

The `code-action-hint` gutter option displays an indicator for whether a code action is available at current selection.

There are currently no options for this section.

#### `[editor.gutters.fold]` Section

The `fold` gutter option shows `›` next to folded blocks and is blank elsewhere, so it doubles
as a spacer. Set `foldable` (e.g. to `"⌄"`) to also mark the lines that start a foldable code
block; finding those costs a little per visible line. Clicking the indicator folds/unfolds the block.
Foldable blocks are computed from the tree-sitter syntax tree, or from indentation
for files without a grammar. Folds can also be toggled with `za` (see the
[view mode keymap](./keymap.md#view-mode)), and `zf` folds the selected lines.
Moving the cursor character- or line-wise skips over folded blocks, while anything else
that places a cursor inside a fold (a search, a jump, `goto_line`, ...) opens that fold.

The `fold` gutter is not shown by default. To enable it, add `fold` to the gutter layout,
for example after a `gutter-line`:

```toml
[editor]
gutters = ["diff", "line-numbers", "spacer", "gutter-line", "fold"]
```

| Key        | Description                                   | Default |
| ---        | ---                                           | ---     |
| `foldable` | Symbol shown for lines that can be folded (none: blank) | `""`    |
| `folded`   | Symbol shown for folded lines                 | `"›"`   |

The gutter is as wide as the widest symbol.

```toml
[editor.gutters.fold]
foldable = "⌄"
folded = "›"
```

### `[editor.soft-wrap]` Section

Options for soft wrapping lines that exceed the view width:

| Key                  | Description                                                  | Default |
| ---                  | ---                                                          | ---     |
| `enable`             | Whether soft wrapping is enabled.                            | `false` |
| `max-wrap`           | Maximum free space left at the end of the line.              | `20`    |
| `max-indent-retain`  | Maximum indentation to carry over when soft wrapping a line. | `40`    |
| `wrap-indicator`     | Text inserted before soft wrapped lines, highlighted with `ui.virtual.wrap` | `"↪ "`    |
| `wrap-at-text-width` | Soft wrap at `text-width` instead of using the full viewport size. | `false` |

Example:

```toml
[editor.soft-wrap]
enable = true
max-wrap = 25 # increase value to reduce forced mid-word wrapping
max-indent-retain = 0
wrap-indicator = ""  # set wrap-indicator to "" to hide it
```

### `[editor.smart-tab]` Section

Options for navigating and editing using tab key.

| Key        | Description | Default |
|------------|-------------|---------|
| `enable` | If set to true, then when the cursor is in a position with non-whitespace to its left, instead of inserting a tab, it will run `move_parent_node_end`. If there is only whitespace to the left, then it inserts a tab as normal. With the default bindings, to explicitly insert a tab character, press Shift-tab. | `true` |
| `supersede-menu` | Normally, when a menu is on screen, such as when auto complete is triggered, the tab key is bound to cycling through the items. This means when menus are on screen, one cannot use the tab key to trigger the `smart-tab` command. If this option is set to true, the `smart-tab` command always takes precedence, which means one cannot use the tab key to cycle through menu items. One of the other bindings must be used instead, such as arrow keys or `C-n`/`C-p`. | `false` |


Due to lack of support for S-tab in some terminals, the default keybindings don't fully embrace smart-tab editing experience. If you enjoy smart-tab navigation and a terminal that supports the [Enhanced Keyboard protocol](https://github.com/helix-editor/helix/wiki/Terminal-Support#enhanced-keyboard-protocol), consider setting extra keybindings:

```toml
[keys.normal]
tab = "move_parent_node_end"
S-tab = "move_parent_node_start"

[keys.insert]
S-tab = "move_parent_node_start"

[keys.select]
tab = "extend_parent_node_end"
S-tab = "extend_parent_node_start"
```

### `[editor.inline-diagnostics]` Section

Options for rendering diagnostics inside the text like shown below

```text
fn main() {
  let foo = bar;
            └─ no such value in this scope
}
```

| Key        | Description | Default |
|------------|-------------|---------|
| `cursor-line` | The minimum severity that a diagnostic must have to be shown inline on the line that contains the primary cursor. Set to `disable` to not show any diagnostics inline. This option does not have any effect when in insert-mode and will only take effect 350ms after moving the cursor to a different line. | `"warning"` |
| `other-lines` | The minimum severity that a diagnostic must have to be shown inline on a line that does not contain the cursor-line. Set to `disable` to not show any diagnostics inline. | `"disable"` |
| `prefix-len` | How many horizontal bars `─` are rendered before the diagnostic text.  | `1` |
| `max-wrap` | Equivalent of the `editor.soft-wrap.max-wrap` option for diagnostics.  | `20` |
| `max-diagnostics` | Maximum number of diagnostics to render inline for a given line  | `10` |

The allowed values for `cursor-line` and `other-lines` are: `error`, `warning`, `info`, `hint`.

The (first) diagnostic with the highest severity that is not shown inline is rendered at the end of the line (as long as its severity is higher than the `end-of-line-diagnostics` config option):

```text
fn main() {
  let baz = 1;
  let foo = bar; a local variable with a similar name exists: baz
            └─ no such value in this scope
}
```

### `[editor.word-completion]` Section

Options for controlling completion of words from open buffers.

| Key                  | Description                                                    | Default  |
| ---                  | ---                                                            | ---      |
| `enable`             | Whether word completion is enabled                             | `true`   |
| `trigger-length`     | Number of word characters to type before triggering completion | `7`      |

Example:

```toml
[editor.word-completion]
enable = true
# Set the trigger length lower so that words are completed more often
trigger-length = 4
```

### `[editor.workspace-trust]` Section

Controls implicit workspace trust. See the [workspace
trust](./workspace-trust.md) chapter for the full feature.

| Key       | Description                                                              | Default     |
| ---       | ---                                                                      | ---         |
| `level`   | The default level of trust for every workspace.                         | `"servers"` |
| `prompt`  | Whether to show a modal when opening a file in an untrusted workspace.   | `true`      |
| `trusted` | Glob patterns whose matching workspaces are trusted without a grant.     | `[]`        |

Example:

```toml
[editor.workspace-trust]
# Even if `false`, the statusline `[⚠]` indicator is still shown.
prompt = false

# "none":     prompt for every workspace.
# "servers":  trust LSP and DAP launches but still gate local config and git;
#             .helix/config.toml, .helix/languages.toml, etc. need :workspace-trust.
# "insecure": trust everything (discouraged).
level = "servers"

# Discouraged: skips .helix/ change detection and trusts anything that lands
# under a matching path. `~` and environment variables are expanded.
trusted = ["~/src/github.com/me/*"]
```
