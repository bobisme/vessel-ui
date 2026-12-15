# Development

```sh
cargo run --release              # the viewer, on your running vessel server
cargo test
cargo clippy --all-targets
```

## Code layout

| File | What it does |
| --- | --- |
| `src/vessel.rs` | The vessel protocol client: `list`, `snapshot`, `dump` |
| `src/mirror.rs` | The poller and the screen sync logic |
| `src/agentbus.rs` | Agent state from `agentbus sessions`, on its own thread |
| `src/layout.rs` | Tile and font-size fitting |
| `src/text.rs` | Font shaping and the glyph atlas |
| `src/gpu.rs` | One instanced quad pipeline for everything on screen |
| `src/scene.rs` | Turns the screens into quads |
| `src/boxdraw.rs` | Box-drawing and block characters as shapes |
| `src/theme.rs` | The settings file and the built-in themes |
| `src/color.rs` | Color math: hex, mixing, OKLCH |

## How it gets the screens

The viewer never attaches to an agent. An attach reads the agent's PTY
directly, so it would take output away from `vessel view` panes and stop the
server's output events while it is open. The viewer uses only `list`,
`snapshot` and `dump` instead:

1. **Exact** (green dot): the viewer replays the agent's transcript ring
   (`dump`) through `vt100 =0.16.2`, the same parser version the server uses,
   and then follows new bytes with `dump --since`. This keeps every attribute,
   including background colors on blank cells. Once a second, and after new
   output, the local screen is checked against the server's plain `snapshot`.
   If they differ while the transcript is not changing, the viewer replays the
   transcript again.
2. **Approx** (amber dot): if a replay cannot match, the viewer draws from
   vessel's colored `snapshot` text. This happens when the 1 MiB ring has
   dropped bytes the screen still depends on, for example with a long-running,
   busy TUI. That text loses background color on blank cells and trailing
   spaces, and does not say whether the cursor is visible. The viewer tries a
   full replay again with backoff (2 s up to 30 s).

The `vt100` version is pinned with `=` in `Cargo.toml`. Update it together
with vessel's.

## agentbus

Once a second, for every running agent, the viewer runs
`agentbus sessions --pid <vessel pid> --json`. agentbus matches that pid or
any process under it, so Codex behind its node shim still resolves. When it
finds several sessions, the viewer shows the one whose state changed last.

## Screenshots

```sh
scripts/screenshots.sh
```

This rebuilds the WebP images in `docs/screenshots/` that the README shows.
It starts a throwaway vessel server on a socket in a temporary folder and
spawns four demo agents. Three print fixed screens from
`scripts/demo_screens.py`; the fourth runs this repository's tests. A
stand-in `agentbus` gives the agents fixed states. Then it renders each image
with `vessel-ui --shot`, which draws the frame offscreen through the same GPU
path as the window. That needs no compositor and gives the same size on every
machine: 1440×900 at 2× scale. Your vessel server, your agents and your
settings are not used.

It needs vessel, python3 and ImageMagick. To add or change an image, edit the
`shot` calls at the end of the script. `--shot-hover` takes `X,Y` in pixels or
a label, to point at that label's first chip.

## Social preview

```sh
scripts/social.sh
```

This builds `docs/social.png` (1280×640) from the main screenshot, so run
`scripts/screenshots.sh` first when the app's look changes. GitHub has no API
for the social preview: upload the file in the repository's Settings, under
General > Social preview. It needs ImageMagick and the Inter font.

## Releasing

```sh
cargo publish --dry-run
cargo publish
```

The crate contains only the source, the README and the license; the
screenshots stay in the repository.
