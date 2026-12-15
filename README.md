# vessel-ui

A live view of every [vessel](https://github.com/bobisme/vessel) agent's
screen, in one GPU-rendered window. Watch a fleet of coding agents work side
by side, see at a glance which ones are busy, idle or waiting for you, and
zoom into any of them.

![vessel-ui with four agents: one working, one blocked on a permission prompt, one idle, and a test run](docs/screenshots/main.webp)

## Features

- **Every screen, exactly.** Each pane keeps its agent's terminal size
  (rows × cols) and gets the font size that fits it, so panes of different
  sizes sit side by side and nothing wraps or crops. Colors, bold, italics and
  the cursor match the real terminal.
- **Agent state at a glance.** With [agentbus](https://github.com/bobisme/agentbus)
  installed, each pane shows whether its agent is working, idle or blocked,
  what it is doing, how long it has been at it, and its model, context size
  and tool calls. A bar at the top counts agents by state.
- **Blocked agents ask for attention.** An agent waiting on a permission
  prompt gets an amber border that breathes until you answer it, because on
  screen it looks just like a slow one.
- **Labels you can read.** Labels such as `project:teapot` show as colored
  chips. The same label has the same color everywhere. Point at a chip to
  light up every agent that shares it; click it to show only those agents.
- **Activity pulse.** A pane's status dot glows when its agent prints
  something, so busy agents stand out from quiet ones.
- **Sharp at any size.** Box-drawing characters and block elements are drawn
  as shapes rather than font glyphs, so borders join up at every font size.
- **Light and dark themes,** any font, and colors you can change in a
  settings file that reloads as you save it.
- **Read-only and safe.** The viewer never attaches to an agent and never
  sends it input, so it cannot interfere with `vessel view` or with the
  agents themselves.

Point at a label to see who shares it:

![Pointing at the project:teapot label: its two agents light up and the others dim](docs/screenshots/spotlight.webp)

The light theme, filtered to one project:

![vessel-ui in the light theme, showing only the project:teapot agents](docs/screenshots/light.webp)

## Install

You need a Rust toolchain and [vessel](https://github.com/bobisme/vessel)
(`cargo install vessel-pty`). Then run:

```sh
cargo install vessel-ui
```

[agentbus](https://github.com/bobisme/agentbus) is optional. If it is
installed (on `PATH` or in `~/.local/bin`), the agent state badges appear
automatically.

## Use

```sh
vessel gui                         # through vessel, using its socket
vessel-ui                          # all running agents
vessel-ui -l batch                 # only agents with all of these labels
vessel-ui --filter project:teapot  # start filtered to a label (click to change)
vessel-ui --zoom worker            # start zoomed into one agent
vessel-ui --all                    # include exited agents (dimmed)
```

The viewer never starts a vessel server; it waits for one to appear.

| Input | Action |
| --- | --- |
| Click a pane | Zoom into it; click again to go back |
| Click a label | Show only agents with that label; click again to show all |
| `1`–`9` | Zoom into the n-th pane shown |
| Esc | Back to the grid, then clear the label filter |
| `q` | Quit |

Options:

| Option | Effect |
| --- | --- |
| `--socket PATH` | vessel server socket (or `VESSEL_SOCKET`; default: vessel's own) |
| `--font FAMILY` | Font family (default: the first installed of Berkeley Mono, JetBrains Mono, …) |
| `--hz N` | Screen polling rate (default 30) |
| `--config FILE` | Settings file (or `VESSEL_UI_CONFIG`) |
| `--no-agentbus` | Don't ask agentbus about agents |
| `--shot FILE.png` | Render one frame to a PNG and exit, without a window (`--shot-size WxH`) |

## Settings

vessel-ui reads `~/.config/vessel/ui.toml` (or
`$XDG_CONFIG_HOME/vessel/ui.toml`) if it exists. Every setting is optional,
and command-line flags override the file.

```toml
font = "JetBrains Mono"
hz = 30                       # read at startup only

[colors]
theme = "dark"                # or "light"; the colors below override it
background = "#090a0d"        # window
terminal = "#111318"          # terminal background
foreground = "#d5d9e0"        # terminal default text
header = "#181b22"            # card title bar
border = "#242832"
border_hover = "#46526a"
separator = "#0d0f13"
shadow = "#00000099"          # #rrggbbaa works too
text = "#e6e9ef"              # UI text: titles,
text_mid = "#aab2c0"          #   secondary text,
text_dim = "#7d8594"          #   hints
cursor = "#c8ccd4"
working = "#8fd18b"           # agentbus states
blocked = "#f2a65a"
idle = "#8a93a6"
exact = "#8fd18b"             # sync state, when agentbus doesn't know the agent
approx = "#e8c072"
pending = "#5c6370"
exited = "#e06c75"
ansi = ["#1d2027", "#e06c75", "#98c379", "#e5c07b",   # colors 0-15; a shorter
        "#61afef", "#c678dd", "#56b6c2", "#abb2bf"]   # list sets only the first ones

[labels]
size = 11                     # chip text size
"project:teapot" = "#a77de8"  # pin a label's color (only its hue is used)
"role:writer" = 140           # or give the hue in degrees
```

The viewer reloads the file about a second after you save it. Colors, the
font and the label settings change in place; `hz` needs a restart. If a value
is wrong (a misspelled key, a color that isn't `#rrggbb`, a font that isn't
installed), that value keeps its default, the rest still apply, and the top
bar shows the problem in amber until you fix it.

## Labels

Labels come from `vessel spawn -l`. A `key:value` label shows its key in
small capitals and its value in bold. Chips are always in the same order:
`project`, `role`, `workspace`, `review`, then the rest as given. When a pane
is too narrow for all of its chips, the rest are counted as `+N`; zoom in to
see them all.

Each label's color comes from a hash of the label. When two labels on screen
would get the same color, one moves to a free color, so different labels only
share a color when there are more than 12 of them. Pin a label's color in the
settings file to keep it fixed.

## The status dot

With agentbus, the dot shows the agent's state: green for working, amber for
blocked, gray for idle. For other programs it shows how closely the pane
follows the real screen: green for exact, amber for approximate, red for
exited. See [docs/development.md](docs/development.md) for how that works.

## Development

See [docs/development.md](docs/development.md).

## License

MIT. See [LICENSE](LICENSE).
