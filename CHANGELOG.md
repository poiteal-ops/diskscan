# Changelog

All notable changes to this project are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.3.0] - 2026-12-19

Adds a Types tab, two treemap colourings with a colour-blind-safe palette, and release
exes built by GitHub Actions.

### Added

- A Types tab beside the pie and list: labelled bars of space by file type and by
  extension in the current folder and below, and its 25 largest files. Clicking a type or
  an extension lights its files up in the treemap (the rest dim) and narrows the
  largest-files list to it.
- "Colour by: Folder | Type" under the treemap. Folder, the new default, gives each of the
  8 biggest items its pie and list colour, so the map stays varied whatever the files are.
- In Type mode, each extension gets its own shade of its type's colour, and extensions no
  type knows get a muted tint instead of flat grey.
- A "Game data" type (`.pak`, `.vpk`, `.bundle`, `.uasset` and similar), and many more known
  extensions (Windows system files, logs, backups, virtual disks, camera raw formats).
- Screenshots in the README.
- Release exes are now built by GitHub Actions (`.github/workflows/release.yml`), ready for
  code signing through the SignPath Foundation once approved. `release.ps1 -Publish` now
  only pushes the tag; the workflow builds and publishes. A "Code signing policy" section
  in the README.
- Version information in the exes (Properties > Details: product name, version, copyright).
- `scripts\release.ps1`, which builds a release exe without the builder's local paths,
  checks it, and can tag and publish the GitHub release. See "Releasing" in the README.

### Changed

- A new colour palette, checked for red-green and blue-yellow colour blindness, used by the
  treemap, the pie and the list alike. The old one had pairs that were hard to tell apart
  even with full colour vision.
- Video and audio share one type ("Video, audio"), to keep the number of colours at 8.
- The legend wraps whole entries onto a new line instead of clipping or splitting them.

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

[Unreleased]: https://github.com/poiteal-ops/diskscan/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/poiteal-ops/diskscan/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/poiteal-ops/diskscan/releases/tag/v0.2.0
