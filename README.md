# dir_walker

A premium terminal directory explorer and analyzer, written in Rust.

Browse folders as a live tree with recursive sizes, folder/file counts, a details
panel and a command bar — with smooth keyboard navigation and a modern TUI.

## Features

- **Interactive tree view** — expand/collapse folders, colored dirs/files/symlinks,
  tree guides, right-aligned human-readable sizes.
- **Live recursive analysis** — sizes, file and folder counts are computed in the
  background with a progress indicator, updating the UI as they arrive.
- **Details panel** — path, size breakdown (`bytes - KB - MB - GB`), modification
  time, contents count, access mode and depth for the selected item.
- **Command bar** — keeps the original command set:
  `cd <path>`, `..`, `go [-d]`, `ls`, `cls`, `help`, `exit`.
  Includes command history (`↑`/`↓`) and `Tab` path completion.
- **Directories-only mode** — toggle with `d` or `go -d`.
- **Responsive layout** — details panel hides automatically on narrow terminals.
- **Fast, native binary** — no runtime dependencies.

## Installation

Requires a Rust toolchain (1.75+).

```bash
cargo build --release
```

The binary is at `target/release/dir_walker(.exe)`.

Optionally install it globally:

```bash
cargo install --path .
```

## Usage

```bash
dir_walker [PATH]
```

`PATH` is optional and defaults to the current working directory.

### Keyboard shortcuts

| Key | Action |
|---|---|
| `↑` / `↓` / `j` / `k` | Move selection |
| `Enter` / `Space` | Expand or collapse a folder |
| `→` / `l` | Expand, or jump to the first child |
| `←` / `h` / `Backspace` | Collapse, or jump to the parent folder |
| `g` / `G` | Jump to first / last item |
| `PgUp` / `PgDn` | Scroll one page |
| `d` | Toggle directories-only mode (`go -d`) |
| `a` | Expand / collapse all loaded folders |
| `r` / `F5` | Rescan the current directory |
| `:` | Open the command bar |
| `?` | Show all shortcuts |
| `q` | Quit |

### Commands (press `:`)

| Command | Action |
|---|---|
| `cd <path>` | Change root directory (`~` = home, relative paths resolve from the current root, `Tab` completes) |
| `..` | Go to the parent directory |
| `go` | Show the full tree (files included) |
| `go -d` | Show directories only |
| `ls` | Refresh the listing |
| `cls` | Clear messages and collapse the tree |
| `help` | Open the shortcut overlay |
| `exit` / `quit` | Leave dir_walker |

## Development

```bash
cargo test     # unit + TUI rendering tests
cargo run -- [PATH]
```

## License

MIT — see [LICENSE](LICENSE).
