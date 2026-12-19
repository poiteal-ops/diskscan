# diskscan

A fast, read-only disk usage explorer for Windows. It scans a drive or folder, then
shows where the space went as a treemap, a pie chart and a sortable list. You can
drill down folder by folder and jump to anything in File Explorer.

It never deletes, moves or changes anything. When you find something to remove, you
remove it yourself in File Explorer, then rescan just that folder.

![diskscan showing C:\Windows: a treemap in which each top-level folder has its own colour, a pie chart of the eight biggest folders and a sortable list](project-docs/screenshots/explorer.png)

![The System32 folder selected: outlined in the treemap, pulled out of the pie, highlighted in the list, with the right-click menu offering Show in File Explorer and Copy path](project-docs/screenshots/selection-menu.png)

## Features

- **Drive picker**: every drive with its label, size, used and free space, plus
  "Choose folder…" for any folder.
- **Fast parallel scan**: a work-queue scanner keeps every core busy. A drive with
  about 760,000 files scans in 2–3 seconds once Windows has cached it. A progress screen
  shows live counts, and you can cancel at any time.
- **Treemap** of the current folder. Every file is a rectangle sized by its space on
  disk, nested inside its folders. Two colourings, switched under the treemap:
  - **Folder** (the default): each of the 8 biggest items has its own colour, the same
    as its pie slice and list row, and everything inside it shares that colour.
  - **Type**: programs, video and audio, archives, images, documents, code, data, game
    data and other. Each extension is a lighter or darker shade of its type's colour.
- **Colour-blind-friendly palette**: the 8 colours were checked for red-green and
  blue-yellow colour blindness against the app's dark background.
- **Pie chart** of the current folder's 8 biggest items, plus "Other".
- **Sortable list** with size, % of the folder, file count and notes (hard link,
  unreadable, link).
- **Types tab** (next to *Contents*, above the pie): for the current folder and everything
  below it, labelled bars of space by type (programs, video and audio, archives…) and by
  extension, with sizes and percentages, plus the 25 largest files. Click a type or an
  extension to light up its files in the treemap and list only its largest files. For
  example, click *Video, audio* to find your biggest videos. Double-click a file to open its
  folder.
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
| Clear the selection, then the highlight | **Esc** |
| See space by type, or the largest files | The **Types** tab above the pie |
| Light up one type or extension | Click its bar in the Types tab (click again to clear) |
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

### Releasing

A plain `cargo build --release` embeds the builder's local paths, including the Windows
user name, in the exe, in panic messages and the debug-file path. Build published copies
with the release script instead:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release.ps1            # build and check only
powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Publish   # then tag and release
```

Without `-Publish`, it runs clippy and the tests, then builds `diskscan-gui.exe` in
`target\dist` with local paths rewritten. It scans the exe to confirm no local paths are
left, launches it once to check that a window opens, and writes the exe, its SHA-256 and
release notes (taken from `CHANGELOG.md`) to `target\dist\assets\v<version>\`. Nothing
leaves your machine.

`-Publish` first checks that there are no uncommitted changes, that the commit is pushed,
that the tag `v<version>` is new and that `CHANGELOG.md` has a dated section for the
version. Then it asks for confirmation and pushes the tag. That starts the
[release workflow](.github/workflows/release.yml) on GitHub, which runs the same checks,
builds the exe, has it signed (see *Code signing policy* below) and creates the GitHub
release. Release exes are never built on a developer's machine. The version comes from
`Cargo.toml`.

To check any exe before sharing it: `scripts\release.ps1 -Check path\to\file.exe`.

## Code signing policy

Release exes are built by GitHub Actions from this repository's source, by the
[release workflow](.github/workflows/release.yml), never on a developer's machine. Anyone
can see exactly which commit and steps produced each release.

**Signing status:** diskscan has applied to the SignPath Foundation's free code signing
program for open-source projects. Until that's approved, releases are **unsigned**, and each
release has a SHA-256 checksum file attached.

**Team roles:**
- Committers and reviewers: [poiteal-ops](https://github.com/poiteal-ops), the owner.
  Contributions from anyone else are reviewed before they're merged.
- Approvers: [poiteal-ops](https://github.com/poiteal-ops) approves every signing request
  by hand.

**Privacy:** This program will not transfer any information to other networked systems
unless specifically requested by the user or the person installing or operating it. In fact
diskscan makes no network connections at all. It reads folder listings, writes a JSON file
only when you export one, and the only program it ever starts is File Explorer, when you
ask for it.

## License

[MIT](LICENSE)
