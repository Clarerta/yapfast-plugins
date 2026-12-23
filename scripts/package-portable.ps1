# Run from a Visual Studio developer shell with the native Yapfast build dependencies.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Folder, [Parameter(Mandatory)][string]$Minisign)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    if (Test-Path -LiteralPath $Folder) { throw 'Use an empty new output path' }
    $env:YAPFAST_COMMIT = git rev-parse HEAD
    if ($LASTEXITCODE -or (git status --porcelain)) { throw 'Commit the release first' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    cargo build --locked --offline --profile fast -p yapfast-plugin-host --bin yapfast-plugins
    if ($LASTEXITCODE) {throw 'Worker build failed'}
    $env:YAPFAST_PORTABLE_HELPER = (Resolve-Path (Join-Path $target 'fast\yapfast-plugins.exe')).Path
    $env:YAPFAST_RELEASE = '1'
    $env:YAPFAST_PORTABLE_CHECKS = '1'
    cargo build --locked --offline --profile fast -p yapfast --bin yapfast
    if ($LASTEXITCODE) {throw 'Client build failed'}
    $out = (New-Item -ItemType Directory -Path $Folder).FullName
    Copy-Item -LiteralPath (Join-Path $target 'fast\yapfast.exe') -Destination $out
    & (Join-Path $PSScriptRoot 'sign-portable.ps1') -Folder $out -Minisign $Minisign
} finally {
    Pop-Location
}
