# Configuration

To override global configuration parameters, create a `config.toml` file located in your config directory:

- Linux and Mac: `~/.config/helix/config.toml`
- Windows: `%AppData%\helix\config.toml`

> 💡 You can easily open the config file by typing `:config-open` within Helix normal mode.

This fork starts from its own config, [`helix-term/src/starter-config.toml`](https://github.com/adishourya/helix/blob/master/helix-term/src/starter-config.toml):
the `blackCurrent` theme, relative line numbers, cards for popups, the `-` menu and more.
Your `config.toml` goes on top of it. A value you set replaces the starter's, a table is
merged key by key, a list replaces the starter's list, and a key binding replaces that
binding (or that whole menu, if you bind the menu's key to a command).

Example config:

```toml
theme = "onedark"

[editor]
line-number = "relative"
mouse = false

[editor.cursor-shape]
insert = "bar"
normal = "block"
select = "underline"

[editor.file-picker]
hidden = false
```

You can use a custom configuration file by specifying it with the `-c` or
`--config` command line argument, for example `hx -c path/to/custom-config.toml`.
You can reload the config file by issuing the `:config-reload` command. Alternatively, on Unix operating systems, you can reload it by sending the USR1
signal to the Helix process, such as by using the command `pkill -USR1 hx`.

Finally, you can have a `config.toml` and a `languages.toml` local to a project by putting it under a `.helix` directory in your repository.
Its settings will be merged with the configuration directory and the built-in configuration.

