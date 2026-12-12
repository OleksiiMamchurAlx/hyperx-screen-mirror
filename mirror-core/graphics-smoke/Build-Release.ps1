[CmdletBinding()]
param([string]$WorkspaceRoot)

$ErrorActionPreference = 'Stop'
$oldCargoHome = $env:CARGO_HOME
$oldCargoFlags = $env:CARGO_ENCODED_RUSTFLAGS
$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$userRoot = [Environment]::GetFolderPath('UserProfile')
$cacheRoot = Join-Path $PSScriptRoot '.cargo-cache'
$targetRoot = Join-Path $PSScriptRoot 'target'
$options = [Collections.Generic.List[string]]::new()

function Add-PathRemaps([string]$Path, [string]$Replacement) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return }
    $normalized = [IO.Path]::GetFullPath($Path).TrimEnd([char[]]@('\', '/'))
    $slash = $normalized.Replace('\', '/')
    foreach ($variant in @($normalized, $slash, ('\\?\' + $normalized), ('//?/' + $slash))) {
        $options.Add("--remap-path-prefix=$variant=$Replacement")
    }
}

Add-PathRemaps $userRoot '/build'
Add-PathRemaps $WorkspaceRoot '/src'
Add-PathRemaps $projectRoot '/src'
Add-PathRemaps $cacheRoot '/build/cargo'
Add-PathRemaps $targetRoot '/build/target'
$options.Add('-C')
$options.Add('target-feature=+crt-static')
$options.Add('-C')
$options.Add('link-arg=/PDBALTPATH:mirror-graphics-smoke.pdb')

Push-Location -LiteralPath $PSScriptRoot
try {
    $env:CARGO_HOME = $cacheRoot
    $env:CARGO_ENCODED_RUSTFLAGS = $options -join [char]0x1f
    foreach ($cargoStep in @(
        @('fmt','--all','--check'),
        @('test','--offline','--locked','-j','2'),
        @('clippy','--offline','--locked','--all-targets','-j','2','--','-D','warnings'),
        @('build','--offline','--locked','--release','-j','2')
    )) {
        & cargo @cargoStep
        if ($LASTEXITCODE -ne 0) { throw "Cargo failed at $($cargoStep[0])" }
    }
    $exe = Join-Path $targetRoot 'release/mirror-graphics-smoke.exe'
    $bytes = [IO.File]::ReadAllBytes($exe)
    $latin1 = [Text.Encoding]::GetEncoding(28591)
    $binary = $latin1.GetString($bytes)
    $tokens = @((Split-Path $userRoot -Leaf))
    if ($WorkspaceRoot) { $tokens += Split-Path $WorkspaceRoot -Leaf }
    foreach ($token in $tokens) {
        if ([string]::IsNullOrWhiteSpace($token)) { continue }
        foreach ($encoding in [Text.Encoding]::ASCII, [Text.Encoding]::Unicode, [Text.Encoding]::BigEndianUnicode) {
            $needle = $latin1.GetString($encoding.GetBytes($token))
            if ($binary.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                throw 'Release binary contains a local build identifier'
            }
        }
    }
    [pscustomobject]@{
        artifact = 'mirror-graphics-smoke.exe'
        sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
        local_identifiers = 'ABSENT_ASCII_UTF16LE_UTF16BE'
    } | ConvertTo-Json -Compress
} finally {
    $env:CARGO_HOME = $oldCargoHome
    $env:CARGO_ENCODED_RUSTFLAGS = $oldCargoFlags
    Pop-Location
}
