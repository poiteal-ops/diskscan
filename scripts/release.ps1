<#
.SYNOPSIS
    Build, check and (optionally) publish a diskscan release.

.DESCRIPTION
    Without -Publish, this only builds and checks; nothing leaves this machine:
      1. cargo clippy --all-targets   (includes the banned-function safety check)
      2. cargo test
      3. Release build of diskscan-gui.exe in target\dist, with local paths stripped:
         the user folder becomes "~" and the repo becomes "diskscan", and the debug-file
         path is cut to the file name. Without this, every exe would carry the builder's
         Windows user name in its panic messages.
      4. Scans the exe for the user folder and repo paths (ASCII and UTF-16); stops if any remain.
      5. Launch test: starts the exe, checks a window appears, closes it.
      6. Copies the exe and its SHA-256 to target\dist\assets\v<version>\ and writes release notes
         from CHANGELOG.md.

    With -Publish, after the same checks and a confirmation prompt, it creates the annotated
    tag v<version> and pushes it. Pushing the tag starts the GitHub Actions workflow
    (.github/workflows/release.yml), which builds the exe on GitHub, has it signed (once code
    signing is set up) and creates the GitHub release. Release exes are always built by GitHub,
    never on this machine, so anyone can check how they were made. -Publish refuses unless the
    working tree has no uncommitted changes, HEAD is already pushed, the tag doesn't exist yet,
    and CHANGELOG.md has a dated section for this version.

    In GitHub Actions (GITHUB_OUTPUT is set), it also writes tag, version and assets outputs
    for the workflow's next steps.

    The version comes from Cargo.toml.

.PARAMETER Publish
    Tag HEAD and push the tag, which starts the release workflow on GitHub (asks first).

.PARAMETER Yes
    With -Publish: skip the confirmation prompt.

.PARAMETER SkipLaunchTest
    Don't start the exe (for machines without a desktop session).

.PARAMETER Check
    Only scan an existing exe for local paths and report; builds nothing.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\release.ps1
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Publish
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Check target\release\diskscan-gui.exe
#>
[CmdletBinding()]
param(
    [switch]$Publish,
    [switch]$Yes,
    [switch]$SkipLaunchTest,
    [string]$Check
)

# This file is kept ASCII-only: Windows PowerShell 5.1 reads a .ps1 without a BOM as ANSI.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Repo = Split-Path -Parent $PSScriptRoot
$Repo = (Resolve-Path $Repo).Path.TrimEnd('\')

function Step([string]$Text) { Write-Host "`n== $Text" -ForegroundColor Cyan }

# Runs a native command and throws if it fails ($ErrorActionPreference doesn't cover exit codes).
function Invoke-Native([string]$What, [scriptblock]$Command) {
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "$What failed (exit code $LASTEXITCODE)." }
}

# Runs a native command silently and returns whether it succeeded. Windows PowerShell 5.1
# turns redirected stderr into a terminating error under 'Stop', so relax it in this scope.
function Test-Native([scriptblock]$Command) {
    $ErrorActionPreference = 'Continue'
    & $Command *> $null
    $LASTEXITCODE -eq 0
}

# Local paths that must not appear in a published exe.
function Get-PrivatePaths {
    $paths = @($env:USERPROFILE, $Repo)
    foreach ($extra in @($env:CARGO_HOME, $env:RUSTUP_HOME)) {
        if ($extra) { $paths += $extra.TrimEnd('\') }
    }
    $paths | Where-Object { $_ } | Select-Object -Unique
}

# Returns the private paths found in the file, searched as ASCII and as UTF-16LE (both byte
# alignments), with backslashes and with forward slashes, ignoring case.
function Find-PrivatePaths([string]$File) {
    $bytes = [IO.File]::ReadAllBytes($File)
    $texts = @(
        [Text.Encoding]::GetEncoding(28591).GetString($bytes),          # Latin-1: one char per byte
        [Text.Encoding]::Unicode.GetString($bytes),
        [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1)
    )
    $found = @()
    foreach ($path in Get-PrivatePaths) {
        foreach ($needle in @($path, $path.Replace('\', '/'))) {
            foreach ($text in $texts) {
                if ($text.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    $found += $path
                }
            }
        }
    }
    $found | Select-Object -Unique
}

function Assert-NoPrivatePaths([string]$File) {
    $found = @(Find-PrivatePaths $File)
    if ($found.Count -gt 0) {
        throw "$File still contains local paths: $($found -join '; '). Do not publish it."
    }
    Write-Host "No local paths found in $File."
}

# ------------------------------------------------------------------ -Check: scan only
if ($PSBoundParameters.ContainsKey('Check')) {
    # An empty -Check is a mistake (e.g. an unset variable), not a request for a full build.
    if (-not $Check) { throw '-Check needs the path of an exe to scan.' }
    $file = (Resolve-Path $Check).Path
    $found = @(Find-PrivatePaths $file)
    if ($found.Count -gt 0) {
        Write-Host "FOUND local paths in ${file}:" -ForegroundColor Red
        $found | ForEach-Object { Write-Host "  $_" }
        exit 1
    }
    Write-Host "No local paths found in $file." -ForegroundColor Green
    exit 0
}

Push-Location $Repo
$savedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$savedTarget = $env:CARGO_TARGET_DIR
try {
    # -------------------------------------------------------------- version and changelog
    $manifest = [IO.File]::ReadAllText((Join-Path $Repo 'Cargo.toml'))
    $m = [regex]::Match($manifest, '(?m)^version\s*=\s*"([^"]+)"')
    if (-not $m.Success) { throw 'No version found in Cargo.toml.' }
    $Version = $m.Groups[1].Value
    $Tag = "v$Version"
    Write-Host "diskscan $Version (tag $Tag)"

    $changelog = [IO.File]::ReadAllText((Join-Path $Repo 'CHANGELOG.md')) -split "`r?`n"
    $start = -1
    for ($i = 0; $i -lt $changelog.Count; $i++) {
        if ($changelog[$i] -match ('^## \[' + [regex]::Escape($Version) + '\]')) { $start = $i; break }
    }
    if ($start -lt 0) { throw "CHANGELOG.md has no '## [$Version]' section." }
    if ($changelog[$start] -notmatch ' - \d{4}-\d{2}-\d{2}') {
        throw "CHANGELOG.md's '## [$Version]' heading has no date (expected '## [$Version] - YYYY-MM-DD')."
    }
    $end = $changelog.Count
    for ($i = $start + 1; $i -lt $changelog.Count; $i++) {
        if ($changelog[$i] -match '^## \[') { $end = $i; break }
    }
    $section = $changelog[($start + 1)..($end - 1)]

    # -------------------------------------------------------------- publish preconditions
    if ($Publish) {
        Step 'Checking that this commit can be published'
        $dirty = git status --porcelain --untracked-files=no
        if ($LASTEXITCODE -ne 0) { throw 'git status failed.' }
        if ($dirty) { throw "Uncommitted changes; commit or stash them first:`n$($dirty -join "`n")" }
        Invoke-Native 'git fetch' { git fetch origin --tags --quiet }
        if (-not (git branch -r --contains HEAD)) { throw 'HEAD is not on the remote yet; push it first.' }
        if (Test-Native { git rev-parse -q --verify "refs/tags/$Tag" }) { throw "Tag $Tag already exists. Bump the version in Cargo.toml first." }
        if (git ls-remote --tags origin "refs/tags/$Tag") { throw "Tag $Tag already exists on the remote." }
        Write-Host 'OK: clean tree, HEAD pushed, tag is new.'
    }

    # -------------------------------------------------------------- gate: lints and tests
    Step 'cargo clippy --all-targets'
    Invoke-Native 'cargo clippy' { cargo clippy --all-targets }
    Step 'cargo test'
    Invoke-Native 'cargo test' { cargo test }

    # -------------------------------------------------------------- release build
    Step 'Release build with local paths stripped (target\dist)'
    # CARGO_ENCODED_RUSTFLAGS separates arguments with 0x1F, so paths with spaces survive.
    # rustc applies the LAST matching remap, so the more specific repo path comes last.
    $flags = @("--remap-path-prefix=$($env:USERPROFILE)=~")
    if ($env:CARGO_HOME)  { $flags += "--remap-path-prefix=$($env:CARGO_HOME.TrimEnd('\'))=cargo-home" }
    if ($env:RUSTUP_HOME) { $flags += "--remap-path-prefix=$($env:RUSTUP_HOME.TrimEnd('\'))=rustup-home" }
    $flags += "--remap-path-prefix=$Repo=diskscan"
    $flags += '-Clink-arg=/PDBALTPATH:%_PDB%'
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1F
    $env:CARGO_TARGET_DIR = Join-Path $Repo 'target\dist'
    Invoke-Native 'cargo build' { cargo build --release --locked --bin diskscan-gui }
    $exe = Join-Path $Repo 'target\dist\release\diskscan-gui.exe'

    Step 'Scanning the exe for local paths'
    Assert-NoPrivatePaths $exe

    # -------------------------------------------------------------- launch test
    if (-not $SkipLaunchTest) {
        Step 'Launch test'
        $p = Start-Process -FilePath $exe -PassThru
        Start-Sleep -Seconds 3
        $p.Refresh()
        if ($p.HasExited) { throw "diskscan-gui.exe exited during start-up (exit code $($p.ExitCode))." }
        $title = $p.MainWindowTitle
        [void]$p.CloseMainWindow()
        if (-not $p.WaitForExit(5000)) { Stop-Process -Id $p.Id -Force }
        if ($title -ne 'diskscan') { throw "Unexpected window title '$title' (expected 'diskscan')." }
        Write-Host "OK: window 'diskscan' opened and closed."
    }

    # -------------------------------------------------------------- assets and notes
    Step 'Release assets'
    $assets = Join-Path $Repo "target\dist\assets\$Tag"
    New-Item -ItemType Directory -Force -Path $assets | Out-Null
    $assetExe = Join-Path $assets 'diskscan-gui.exe'
    Copy-Item $exe $assetExe -Force
    $hash = (Get-FileHash $assetExe -Algorithm SHA256).Hash.ToLowerInvariant()
    $utf8 = New-Object Text.UTF8Encoding($false)   # no BOM
    [IO.File]::WriteAllText((Join-Path $assets 'diskscan-gui.exe.sha256'), "$hash *diskscan-gui.exe`n", $utf8)

    # Join hard-wrapped lines (GitHub shows each newline in release notes as a line break)
    # and turn the changelog's ### headings into ## headings.
    $body = New-Object Collections.Generic.List[string]
    foreach ($line in $section) {
        $isNewBlock = $line -match '^\s*([-*]|#|\d+\.)\s' -or $line.StartsWith('```')
        if ($body.Count -gt 0 -and $body[$body.Count - 1].Trim() -and $line.Trim() -and -not $isNewBlock) {
            $body[$body.Count - 1] = $body[$body.Count - 1].TrimEnd() + ' ' + $line.Trim()
        } else {
            $body.Add(($line -replace '^### ', '## '))
        }
    }
    $robot = [char]::ConvertFromUtf32(0x1F916)
    $notes = @(
        'Read-only disk usage explorer for Windows 10/11 (64-bit): a treemap, a pie chart and a sortable list of where your space went. It never deletes, moves or changes anything.'
        ''
        '## Download'
        ''
        '**diskscan-gui.exe** is one file, with no installer. Download it and run it.'
        ''
        "- Windows SmartScreen may warn that the app is unrecognised: new downloads build up reputation over time. Choose *More info*, then *Run anyway*, or build it yourself from source (see the README)."
        '- For complete totals, right-click it and choose *Run as administrator*. It stays read-only.'
        '- SHA-256 checksum: `diskscan-gui.exe.sha256`, attached below.'
        '- Built by GitHub Actions from this tag. [Code signing policy](https://github.com/poiteal-ops/diskscan#code-signing-policy)'
        ''
    ) + $body.ToArray() + @('', "$robot Done with Claude Code, Codex and Qwen.", '')
    $notesFile = Join-Path $assets 'notes.md'
    [IO.File]::WriteAllText($notesFile, ($notes -join "`n"), $utf8)

    Write-Host "Assets in ${assets}:"
    Write-Host "  diskscan-gui.exe         SHA-256 $hash"
    Write-Host '  diskscan-gui.exe.sha256'
    Write-Host '  notes.md                 (release notes from CHANGELOG.md)'

    # In GitHub Actions: hand the results to the workflow's next steps.
    if ($env:GITHUB_OUTPUT) {
        [IO.File]::AppendAllText($env:GITHUB_OUTPUT, "tag=$Tag`nversion=$Version`nassets=$assets`n", $utf8)
    }

    if (-not $Publish) {
        Write-Host "`nBuilt and checked; nothing was published. Re-run with -Publish to release $Tag." -ForegroundColor Green
        return
    }

    # -------------------------------------------------------------- publish
    Step "Publishing $Tag"
    $remote = git remote get-url origin
    if (-not $Yes) {
        $answer = Read-Host "This tags HEAD as $Tag and pushes the tag to $remote. GitHub Actions then builds, signs and creates a PUBLIC release. Type $Tag to go ahead"
        if ($answer -ne $Tag) { Write-Host 'Not published.'; return }
    }
    Invoke-Native 'git tag' { git tag -a $Tag -m "diskscan $Version" }
    Invoke-Native 'git push tag' { git push origin $Tag }
    Write-Host "Pushed $Tag. GitHub Actions now builds and publishes the release; follow it with: gh run watch" -ForegroundColor Green
}
finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $savedFlags
    $env:CARGO_TARGET_DIR = $savedTarget
    Pop-Location
}
