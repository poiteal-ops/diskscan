# Changelog

All notable changes to this project are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [0.2.0] - 2026-12-19

First public release. Adds the desktop app.

### Added

- `diskscan-gui`, a desktop app (egui / eframe):
  - A drive picker with each drive's label, size, used and free space, and "Choose
    folder…".
  - A scan progress screen with live counts and Cancel.
  - A treemap of the current folder, coloured by file type, with a legend.
  - A pie chart of the 8 biggest items plus "Other", and a sortable list. Selection is
    linked across all three views.
  - Navigation by double-click, breadcrumb, Up button and Backspace.
  - A right-click menu with *Show in File Explorer* (a file's folder opens with the file
    selected) and *Copy path*.
  - *Rescan this folder*, which refreshes one folder without a full rescan.
  - *Export JSON*, in the same format as `diskscan --audit`.
  - `diskscan-gui PATH` starts scanning PATH straight away.
- A parallel work-queue scanner. It keeps all cores busy even when one folder holds
  most of the files, and is about 1.8× faster than 0.1.0 on the same drive.
- `diskscan --tree DEPTH [ROOT] [--threads N]`, which prints the folder tree with
  timing and peak memory use.
- A build-time safety check: `clippy.toml` bans delete, rename, copy, write and
  process-launch functions, and `cargo clippy` fails on any use of them.
- Unit tests for JSON escaping, directory-record parsing, the treemap layout, tree
  totals, hard links, rescans, the scanner and the export.

### Changed

- The code is split into a library and two programs (`diskscan`, `diskscan-gui`).
- The JSON output refuses file names that don't end in `.json`.
- Folders on file systems that don't support the fast listing API (such as some network
  shares) are now listed with the standard Rust API instead of being skipped.

### Fixed

- `--audit` treated every file with file ID 0 (file systems without file IDs) as a hard
  link of every other such file. It now ignores ID 0.

## [0.1.0]

Command-line tool only. Not released separately; its code is included in 0.2.0.

### Added

- `diskscan [ROOT] [JSON_OUT]`: a table of ROOT's top-level folders by size, plus JSON.
- `diskscan --audit [ROOT] [JSON_OUT]`: space on disk from directory listings, hard links
  counted once, and space that a listing can't see (metadata and denied folders).

[0.2.0]: https://github.com/poiteal-ops/diskscan/releases/tag/v0.2.0
