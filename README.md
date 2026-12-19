# diskscan

A fast, read-only disk usage explorer for Windows. It scans a drive or folder, then
shows where the space went as a treemap, a pie chart and a sortable list. You can
drill down folder by folder and jump to anything in File Explorer.

It never deletes, moves or changes anything. When you find something to remove, you
remove it yourself in File Explorer, then rescan just that folder.

## Features

- **Drive picker**: every drive with its label, size, used and free space, plus
  "Choose folder…" for any folder.
- **Fast parallel scan**: a work-queue scanner keeps every core busy. A drive with
  about 760,000 files scans in 2–3 seconds once Windows has cached it. A progress screen
  shows live counts, and you can cancel at any time.
- **Treemap** of the current folder. Every file is a rectangle sized by its space on
  disk, nested inside its folders and coloured by file type: video, audio, images,
  archives, models, code, executables, documents.
- **Pie chart** of the current folder's 8 biggest items, plus "Other".
- **Sortable list** with size, % of the folder, file count and notes (hard link,
  unreadable, link).
- **Linked selection**: click an item in any view and the other two highlight it.
- **Navigation**: double-click a folder to open it. The breadcrumb, the **Up** button
  and **Backspace** go back up.
- **Right-click**: *Show in File Explorer* opens a folder, or opens a file's folder with
  the file selected. *Copy path* copies the full path.
- **Rescan this folder**: refreshes one folder after you've cleaned it up, without
  rescanning the whole drive.
- **Export JSON**: saves the current folder's breakdown to a `.json` file.
- **Accurate totals**: it counts space *on disk* (allocation size, so compressed and
  sparse files are counted correctly), counts each hard-linked file once, and doesn't
  follow junctions or symbolic links.

## Safety

diskscan is built to be safe to run on any drive:

- **Read-only.** It never deletes, renames, moves or writes files. The one exception is
  a JSON export that you ask for, and that refuses any file name not ending in `.json`.
- **Never opens your files.** Sizes come from directory listings only. It opens folders,
  never the files inside them.
- **Launches nothing but File Explorer**, and only when you choose *Show in File
  Explorer*. Paths are passed straight to the Windows shell API, never through a
  command line, so file names can't inject commands.
- **Enforced by the build, not just by intent.** [`clippy.toml`](clippy.toml) bans every
  delete, rename, copy, write and process-launch function, and `Cargo.toml` turns any use
  of them into a compile error under `cargo clippy`. The four permitted calls are each
  marked with a local `#[allow]` and a comment saying why.
- **Errors are never fatal.** Folders it can't read are counted and reported in the
  status bar, and the scan carries on.

## Requirements

- Windows 10 or 11 (64-bit). The scanner uses Windows directory-listing APIs, so it
  doesn't build on other systems.
- To build: a recent stable [Rust](https://rustup.rs/) toolchain (edition 2024) for
  `x86_64-pc-windows-msvc`, and the Microsoft C++ build tools (Visual Studio's "Desktop
  development with C++" workload, which includes the Windows SDK).

## Build

```powershell
git clone https://github.com/poiteal-ops/diskscan.git
cd diskscan
cargo build --release
```

This builds two programs in `target\release\`:

| Program | What it is |
|---|---|
| `diskscan-gui.exe` | The desktop app (about 7 MB, no installer, no console window). |
| `diskscan.exe` | A command-line version with the same scanner. |

## Use the desktop app

```powershell
.\target\release\diskscan-gui.exe              # start at the drive picker
.\target\release\diskscan-gui.exe D:\Projects  # scan this folder straight away
```

`cargo run --release` also starts the desktop app. You can copy `diskscan-gui.exe`
anywhere: it's a single file with no dependencies.

| To… | Do this |
|---|---|
| Select an item | Click it in the treemap, the pie or the list |
| Open a folder | Double-click it in the treemap or the list, or click its pie slice |
| Go up a level | **Backspace**, the **↑ Up** button, or a part of the breadcrumb |
| Clear the selection | **Esc** |
| Show an item in File Explorer | Right-click → *Show in File Explorer* |
| Sort the list | Click a column header (click again to reverse) |
| Refresh after cleaning up | *Rescan this folder* |

### Run as administrator for complete totals

Without administrator rights, Windows blocks some system folders such as
`System Volume Information` and `WindowsApps`. diskscan counts those folders and shows
the number in the status bar, but can't measure what's inside them. For complete totals,
right-click `diskscan-gui.exe` → *Run as administrator*. diskscan is still read-only
when it runs as administrator.

### Why the total can differ from what Windows reports

Windows' "used space" includes things no directory listing can see: NTFS metadata,
denied system folders, and the space taken by shadow copies. diskscan also counts each
hard-linked file once, while some tools count every name. So diskscan's total is usually
a little *below* Windows' figure, and the status bar tells you how many folders it
couldn't read.

## Use the command line

```text
diskscan [ROOT] [JSON_OUT]                  table of ROOT's top-level folders, plus JSON
diskscan --audit [ROOT] [JSON_OUT]          on-disk sizes, hard links and unseen space
diskscan --tree DEPTH [ROOT] [--threads N]  folder tree DEPTH levels deep, with timing and memory
```

- `ROOT` defaults to `D:\`. Pass a path to scan something else, e.g.
  `diskscan --tree 2 C:\Users`.
- `JSON_OUT` defaults to `diskscan.json` (or `diskscan-audit.json` with `--audit`) in the
  current folder, and must end in `.json`. The desktop app's *Export JSON* uses the same
  format as `--audit`.
- `--threads N` sets the number of scanner threads (default: the number of CPU cores,
  between 2 and 16).

The JSON contains folder names and sizes from your disk. Think before sharing it.

## How it works

| Module | Role |
|---|---|
| [`src/ntfs.rs`](src/ntfs.rs) | Lists a folder with `GetFileInformationByHandleEx(FileIdBothDirectoryInfo)`, which returns each entry's allocation size and file ID without opening the file. |
| [`src/scan.rs`](src/scan.rs) | Parallel scanner: worker threads take folders from a shared stack (`Mutex` + `Condvar`) and send listings over a channel to one thread that builds the tree. Atomic counters feed the progress screen; an atomic flag cancels. |
| [`src/tree.rs`](src/tree.rs) | The whole tree in one `Vec`, with nodes referring to each other by index. Children always come after their parent, so folder totals take one backward pass. Hard links are detected by file ID. |
| [`src/treemap.rs`](src/treemap.rs) | Squarified treemap layout (Bruls, Huizing and van Wijk, 2000), a pure function with unit tests. |
| [`src/actions.rs`](src/actions.rs) | *Show in File Explorer*: the only place that calls the shell. |
| [`src/export.rs`](src/export.rs) | JSON export: the only place that writes a file. |
| [`src/bin/diskscan-gui.rs`](src/bin/diskscan-gui.rs) | The desktop app, built with [egui / eframe](https://github.com/emilk/egui). |
| [`src/bin/diskscan.rs`](src/bin/diskscan.rs) | The command-line program. |

## Development

```powershell
cargo test                   # unit tests
cargo clippy --all-targets   # lints, including the banned-function check
```

`cargo build` alone does **not** run the banned-function check; `cargo clippy` does.
Run it before every commit.

## License

[MIT](LICENSE)
