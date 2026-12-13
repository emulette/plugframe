#requires -Version 7.0
# Windows counterpart of verify-macos.sh: installs plughost's command, the helper the bundle tests load the bundles
# with, builds the probes' bundles (and, given the AAX SDK, their AAX) and the examples' VST3 and CLAP bundles, which
# the tests load, checks that their VST3 and CLAP libraries export the formats' entry points alone, builds the editor
# without egui's fonts, then every test and Clippy check. The format validators, `plughost check`, formatting,
# documentation and the dependency check are the macOS script's alone. Stops at the first failure.
#
# -Examples runs the format validators on the probes', the examples' and the templates' bundles, and nothing else: the
# local check before a release.
param([switch]$Examples)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

function Invoke-Step {
    param([string]$Program, [string[]]$Arguments)
    Write-Output "> $Program $($Arguments -join ' ')"
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Push-Location $root
try {
    # The packages whose bundles the tests load, or with -Examples are validated, the templates' only then.
    $packages = @(
        'plugframe-probe',
        'plugframe-probe-midi',
        'plugframe-probe-instrument',
        'plugframe-probe-wide',
        'plugframe-example-gain',
        'plugframe-example-meter',
        'plugframe-example-lookahead',
        'plugframe-example-analysis',
        'plugframe-example-ducker',
        'plugframe-example-presets',
        'plugframe-example-window',
        'plugframe-example-synth',
        'plugframe-example-chords',
        'plugframe-template',
        'plugframe-template-instrument'
    )
    if ($Examples) {
        foreach ($package in $packages) {
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', $package)
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', $package)
        }
        exit 0
    }
    # The plughost the bundle tests use; its helpers must be of the same version.
    $plughostVersion = '0.4.0'
    Invoke-Step 'cargo' @('install', '--locked', '--quiet', 'plughost-cli', '--version', $plughostVersion, '--root', 'target/plughost')
    foreach ($package in $packages) {
        if ($package -notlike 'plugframe-template*') {
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', $package)
        }
    }
    # The library each VST3 and CLAP bundle holds exports the formats' entry points alone, as dumpbin, of Visual
    # Studio's C++ tools, lists them.
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
    if (-not $dumpbin) { throw "dumpbin is not found: install Visual Studio's C++ tools" }
    $entryPoints = (@('GetPluginFactory', 'InitDll', 'ExitDll', 'clap_entry') | Sort-Object) -join ' '
    foreach ($library in Get-ChildItem 'target/bundles' -Filter '*.clap' -File) {
        Write-Output "> the exports of $($library.Name)"
        $exported = (& $dumpbin '/nologo' '/exports' $library.FullName |
            Select-String '^\s+\d+\s+[0-9A-F]+\s+[0-9A-F]+\s+(\S+)' |
            ForEach-Object { $_.Matches[0].Groups[1].Value } |
            Sort-Object) -join ' '
        if ($exported -ne $entryPoints) { throw "$($library.Name) exports $exported, where it is to export $entryPoints" }
    }
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if ($env:AAX_SDK_DIR) {
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-probe')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-probe-midi')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-probe-instrument')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-probe-wide')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-analysis')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-ducker')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-lookahead')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-synth')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-chords')
    } else {
        Write-Output 'AAX_SDK_DIR is unset: skipping the AAX builds'
    }
    # The editor without egui's fonts, as a plugin that sets its own builds it.
    Invoke-Step 'cargo' @('clippy', '--package', 'plugframe-ui', '--no-default-features', '--all-targets', '--locked', '--', '-D', 'warnings')
    Invoke-Step 'cargo' @('test', '--workspace', '--locked')
    Invoke-Step 'cargo' @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings')
}
finally {
    Pop-Location
}
