#requires -Version 7.0
# What CI runs on Windows, as CONTRIBUTING.md describes; stops at the first failure. scripts/packages.txt lists the
# packages and what is done with each.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

function Invoke-Step {
    param([string]$Program, [string[]]$Arguments)
    Write-Output "> $Program $($Arguments -join ' ')"
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Push-Location $root
$configuredTarget = $env:CARGO_TARGET_DIR
try {
    # The folder the bundles are looked for in below and by their tests, whatever target folder is configured.
    $env:CARGO_TARGET_DIR = Join-Path $root 'target'
    # The packages and what is done with each, as scripts/packages.txt lists them.
    $packages = Get-Content 'scripts/packages.txt' | Where-Object { $_ -and -not $_.StartsWith('#') } | ForEach-Object {
        $package, $null, $words = $_ -split ':', 3
        [pscustomobject]@{ Package = $package; Words = -split $words }
    }
    # The plughost the bundle tests use, as Cargo.lock pins it; its helpers must be of the same version.
    $lock = Get-Content 'Cargo.lock' -Raw
    if ($lock -notmatch '(?m)^name = "plughost"\r?\nversion = "([^"]+)"') { throw 'Cargo.lock names no version of plughost' }
    $plughostVersion = $Matches[1]
    Invoke-Step 'cargo' @('install', '--locked', '--quiet', 'plughost-cli', '--version', $plughostVersion, '--root', 'target/plughost')
    foreach ($package in ($packages | Where-Object { $_.Words -notcontains 'template' })) {
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', $package.Package)
        if ($package.Words -contains 'probe') {
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', $package.Package)
        }
        if ($package.Words -contains 'presets') {
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'presets', '--package', $package.Package)
        }
    }
    # The library in the probe's VST3 and CLAP bundles exports the formats' entry points alone, as dumpbin, of Visual
    # Studio's C++ tools, lists them.
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
    if (-not $dumpbin) { throw "dumpbin is not found: install Visual Studio's C++ tools" }
    $entryPoints = (@('GetPluginFactory', 'InitDll', 'ExitDll', 'clap_entry') | Sort-Object) -join ' '
    Write-Output "> the exports of the probe's library"
    $exported = (& $dumpbin '/nologo' '/exports' 'target/bundles/plugframe Probe.clap' |
        Select-String '^\s+\d+\s+[0-9A-F]+\s+[0-9A-F]+\s+(\S+)' |
        ForEach-Object { $_.Matches[0].Groups[1].Value } |
        Sort-Object) -join ' '
    if ($exported -ne $entryPoints) { throw "the probe's library exports $exported, where it is to export $entryPoints" }
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if ($env:AAX_SDK_DIR) {
        foreach ($package in ($packages | Where-Object { $_.Words -contains 'aax' })) {
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', $package.Package)
        }
    } else {
        Write-Output 'AAX_SDK_DIR is unset: skipping the AAX builds'
    }
    Invoke-Step 'cargo' @('test', '--workspace', '--locked')
    Invoke-Step 'cargo' @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings')
}
finally {
    $env:CARGO_TARGET_DIR = $configuredTarget
    Pop-Location
}
