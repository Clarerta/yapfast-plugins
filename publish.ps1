# Builds this fork's Windows portable build, publishes it as a GitHub release,
# and leaves the next start of older copies to update themselves.
#
#   .\publish.ps1                 # next patch version, for example 0.5.1 -> 0.5.2
#   .\publish.ps1 -Version 0.6.1  # a version of your choice
#   .\publish.ps1 -Notes "..."    # release notes instead of the default line
#
# Needs GitHub CLI logged in (`gh auth login`) and Git Bash for
# `scripts/set-version`. The working tree must be clean: commit your changes
# first. The build needs the Yapfast window closed, since Windows locks a
# running executable.

[CmdletBinding()]
param(
    [string]$Version,
    [string]$Notes = ""
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
Set-Location $root

function Stop-Publish([string]$Message) {
    Write-Host "publish: $Message" -ForegroundColor Red
    exit 1
}

function Find-Gh {
    $command = Get-Command gh -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    foreach ($candidate in @(
        "$env:ProgramFiles\GitHub CLI\gh.exe",
        "${env:ProgramFiles(x86)}\GitHub CLI\gh.exe",
        "$env:LOCALAPPDATA\Microsoft\WinGet\Links\gh.exe"
    )) {
        if (Test-Path $candidate) { return $candidate }
    }
    Stop-Publish 'GitHub CLI is not installed. Install it with: winget install --id GitHub.cli'
}

$gh = Find-Gh
& $gh auth status *> $null
if ($LASTEXITCODE -ne 0) {
    Stop-Publish 'GitHub CLI is not logged in. Run: gh auth login'
}

if (-not (Test-Path (Join-Path $root '.git'))) {
    Stop-Publish "$root is not a git repository"
}
$status = & git status --porcelain
if ($LASTEXITCODE -ne 0) {
    Stop-Publish 'git status failed'
}
if ($status) {
    Stop-Publish "commit or stash these changes first:`n$status"
}

$cargoToml = Join-Path $root 'Cargo.toml'
$manifest = [IO.File]::ReadAllText($cargoToml)
$found = [regex]::Match($manifest, '(?m)^version = "(\d+)\.(\d+)\.(\d+)"')
if (-not $found.Success) {
    Stop-Publish 'Cargo.toml has no stable version'
}
if (-not $Version) {
    $Version = '{0}.{1}.{2}' -f $found.Groups[1].Value, $found.Groups[2].Value, ([int]$found.Groups[3].Value + 1)
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    Stop-Publish "version must be X.Y.Z, not $Version"
}

$bash = @(
    "$env:ProgramFiles\Git\bin\bash.exe",
    "$env:ProgramFiles\Git\usr\bin\bash.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $bash) {
    Stop-Publish 'Git Bash not found; install Git for Windows'
}
& $bash (Join-Path $root 'scripts/set-version') $Version
if ($LASTEXITCODE -ne 0) {
    Stop-Publish 'scripts/set-version failed'
}

$env:YAPFAST_RELEASE = '1'
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = 'C:\yft'
}
& cargo build --locked --profile fast
if ($LASTEXITCODE -ne 0) {
    Stop-Publish 'cargo build failed'
}
$built = Join-Path (Join-Path $env:CARGO_TARGET_DIR 'fast') 'yapfast.exe'
if (-not (Test-Path $built)) {
    Stop-Publish "build output not found: $built"
}

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
$asset = Join-Path $dist 'yapfast.exe'
Copy-Item $built $asset -Force
$hash = (Get-FileHash $asset -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText(
    (Join-Path $dist 'SHA256SUMS.txt'),
    "$hash  *yapfast.exe`n",
    [Text.Encoding]::ASCII
)

$tag = "v$Version"
if (& git rev-parse -q --verify "refs/tags/$tag") {
    Stop-Publish "tag $tag already exists"
}
& git add -A
& git commit -m "Yapfast $Version"
if ($LASTEXITCODE -ne 0) {
    Stop-Publish 'git commit failed'
}
& git tag $tag
& git push origin HEAD
if ($LASTEXITCODE -ne 0) {
    Stop-Publish 'git push failed'
}
& git push origin $tag
if ($LASTEXITCODE -ne 0) {
    Stop-Publish 'pushing the tag failed'
}

if (-not $Notes) {
    $Notes = "Yapfast $Version (plugins build), based on upstream v0.5.0."
}
& $gh release create $tag $asset (Join-Path $dist 'SHA256SUMS.txt') `
    --title "Yapfast $Version (plugins)" `
    --notes $Notes
if ($LASTEXITCODE -ne 0) {
    Stop-Publish 'gh release create failed'
}

Write-Host "Published Yapfast $Version. Older copies will offer it on their next start." -ForegroundColor Green
