# Run in PowerShell 7 under the Windows account that protects the release key.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Folder,
    [Parameter(Mandatory)][string]$Minisign
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
$version = [regex]::Match($manifest,'(?m)^version = "(\d+\.\d+\.\d+-plugins\.\d+)"').Groups[1].Value
if (!$version) { throw 'Expected a plugins release version' }
$exe = Join-Path $Folder 'yapfast.exe'
if ((Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -ne $version) { throw 'Unexpected executable version' }
$dir = Join-Path $env:LOCALAPPDATA 'YapfastReleaseSigning'
$secret = Join-Path $dir 'plugins-ed25519.key.dpapi'
$pub = Join-Path $root 'packaging\keys\plugins.pub'
$sums = Join-Path $Folder 'SHA256SUMS.txt'
$sig = "$sums.minisig"
$hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText($sums, ("$hash  yapfast.exe" + [char]10), [Text.Encoding]::ASCII)
$tmp = Join-Path $dir ([IO.Path]::GetRandomFileName())
try {
    $key = [Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($secret),$null,[Security.Cryptography.DataProtectionScope]::CurrentUser)
    [IO.File]::WriteAllBytes($tmp,$key)
    & $Minisign -S -s $tmp -m $sums -x $sig -t "yapfast v$version SHA256SUMS.txt"
    if ($LASTEXITCODE) {throw 'Signing failed'}
} finally {
    if ($key) {[Array]::Clear($key,0,$key.Length)}
    if (Test-Path -LiteralPath $tmp) {Remove-Item -LiteralPath $tmp}
}
& $Minisign -V -H -p $pub -m $sums -x $sig
if ($LASTEXITCODE) {throw 'Invalid release signature'}
