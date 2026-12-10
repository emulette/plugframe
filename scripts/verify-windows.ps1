#requires -Version 7.0
# Windows counterpart of verify-macos.sh: installs plughost's command, the helper the bundle tests load the bundles
# with, builds the probe's bundles (and, given the AAX SDK, its AAX) and the examples' VST3 and CLAP bundles, which the
# tests load, then every test and Clippy check. The format validators, `plughost check`, formatting, documentation and
# the dependency check are the macOS script's alone. Stops at the first failure.
#
# -Examples runs the format validators on the probe's, the examples' and the template's bundles, and nothing else: the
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
    # The packages whose bundles the tests load, or with -Examples are validated, the template's only then.
    $packages = @(
        'plugframe-probe',
        'plugframe-example-gain',
        'plugframe-example-meter',
        'plugframe-example-lookahead',
        'plugframe-example-analysis',
        'plugframe-example-ducker',
        'plugframe-example-presets',
        'plugframe-example-window',
        'plugframe-template'
    )
    if ($Examples) {
        foreach ($package in $packages) {
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', $package)
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', $package)
        }
        exit 0
    }
    # The plughost the bundle tests use; its helpers must be of the same version.
    $plughostVersion = '0.3.0'
    Invoke-Step 'cargo' @('install', '--locked', '--quiet', 'plughost-cli', '--version', $plughostVersion, '--root', 'target/plughost')
    foreach ($package in $packages) {
        if ($package -ne 'plugframe-template') {
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', $package)
        }
    }
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if ($env:AAX_SDK_DIR) {
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-probe')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-analysis')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-ducker')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-lookahead')
    } else {
        Write-Output 'AAX_SDK_DIR is unset: skipping the AAX builds'
    }
    Invoke-Step 'cargo' @('test', '--workspace', '--locked')
    Invoke-Step 'cargo' @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings')
}
finally {
    Pop-Location
}
