# dir_walker

A premium terminal directory explorer and analyzer, written in Rust.

The tree is rooted at the **filesystem root** (`This PC` with all drives on Windows,
`/` elsewhere) and opens expanded on the starting folder, so you can move freely
up and down the whole filesystem — up to `This PC` and across drives.

## Features

- **Full filesystem tree** — virtual root, drives, folders and files; the starting
  folder is expanded and selected automatically, with its ancestors already open.
- **Move anywhere** — arrow keys / `Enter` / `←` navigate the tree; `cd <path>`,
  `..` and `go` in the command bar jump anywhere (absolute paths, relative to the
  selected folder, `~` for home, `Tab` completion).
- **Lazy background analysis** — folder sizes, file and folder counts are computed
  in the background when a folder is opened (or on demand with `s`), with a
  progress bar (files scanned / total files) and the name of the folder being
  analyzed. Nothing is scanned unless you open or ask for it, so starting on a
  drive root stays instant.
- **Persistent scan cache** — scan results are saved and reused across sessions,
  so folders already analyzed are not scanned again from scratch. The details
  panel shows the date of the last scan (without time); the Analyzing block appears
  only when the selected folder (or one of its subfolders) is actually being
  scanned. Press `r` / `ls` (or run `:rescan`) to force a fresh scan.
- **Details panel** — path, size breakdown (`bytes - KB - MB - GB`), modification
  time, contents count, access mode and depth for the selected item.
- **Allocation map (treemap)** — under the details, a WinDirStat-style map of how
  the selected folder's space is distributed among its children (folders and
  files), colored by type. Click a block to select the corresponding folder or
  file in the tree; `Tab` moves keyboard focus into the map to move between
  blocks with the arrows and `Enter` to open a folder inside the map.
- **Command bar** — `cd <path>`, `..`, `go [-d]`, `scan`, `rescan`, `ls`, `cls`,
  `help`, `exit`, with history (`↑`/`↓`) and `Tab` path completion.
- **Directories-only mode** — toggle with `d` or `go -d`.
- **Responsive layout** — details panel hides automatically on narrow terminals.
- **Fast, native binary** — no runtime dependencies.

## Installation

Requires a Rust toolchain (1.75+).

```bash
cargo build --release
```

The binary is at `target/release/dir_walker(.exe)`.
On Windows you can also double-click/run `dir_walker.bat`, which builds the
release binary if missing and starts it.

Optionally install it globally:

```bash
cargo install --path .
```

## Usage

```bash
dir_walker [PATH]
```

`PATH` is optional and defaults to the current working directory. The app opens
on `PATH`, which is expanded and analyzed, while the rest of the filesystem stays
reachable above and around it.

### Keyboard shortcuts

| Key | Action |
|---|---|
| `↑` / `↓` / `j` / `k` | Move selection |
| `Enter` / `Space` | Expand or collapse a folder |
| `→` / `l` | Expand, or jump to the first child |
| `←` / `h` / `Backspace` | Collapse, or go to the parent folder (up to `This PC`) |
| `g` / `G` | Jump to first / last item |
| `PgUp` / `PgDn` | Scroll one page |
| `d` | Toggle directories-only mode (`go -d`) |
| `a` | Expand / collapse loaded folders |
| `s` | Analyze folder sizes (reuses saved scan results if available) |
| `r` / `F5` | Reload and force a fresh analysis of the selected folder |
| `Tab` | Focus the allocation map (`Tab` / `Esc` to go back) |
| `←↑↓→` (in map) | Move selection between allocation blocks |
| `Enter` (in map) | Open the selected folder inside the map |
| Mouse click | Click an allocation block to select it in the tree |
| `:` | Open the command bar |
| `?` | Show all shortcuts |
| `q` | Quit |

### Commands (press `:`)

| Command | Action |
|---|---|
| `cd <path>` | Jump to a directory: absolute, relative to the selected folder, or `~` for home (`Tab` completes) |
| `..` | Go to the parent folder (`cd ..` works too) |
| `go` | Show the full tree (files included) |
| `go -d` | Show directories only |
| `scan` | Analyze the selected folder (reuses saved scan results) |
| `rescan` | Force a fresh scan of the selected folder (`scan -f` works too) |
| `ls` | Reload and force a fresh analysis of the selected folder |
| `cls` | Clear messages and collapse folders |
| `help` | Open the shortcut overlay |
| `exit` / `quit` | Leave dir_walker |

## Development

```bash
cargo test     # unit + TUI rendering tests
cargo run -- [PATH]
```

## License

MIT — see [LICENSE](LICENSE).
