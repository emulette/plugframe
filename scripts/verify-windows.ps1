#requires -Version 7.0
# Windows counterpart of verify-macos.sh: installs plughost's command, which checks the bundles and is the
# helper the bundle tests load them with, builds the probe's bundles (and, given the AAX SDK, its AAX) and the
# examples' and the template's VST3 and CLAP bundles, runs the format validators and `plughost check` on them, then
# every test, formatting, Clippy, documentation and dependency check.
# Stops at the first failure.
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
    # The plughost the bundle tests use; its helpers must be of the same version.
    $plughostVersion = '0.2.9'
    $plughost = Join-Path $root 'target/plughost/bin/plughost.exe'
    Invoke-Step 'cargo' @('install', '--locked', '--quiet', 'plughost-cli', '--version', $plughostVersion, '--root', 'target/plughost')
    # The probe, which has every feature: every format and every check.
    $probe = 'plugframe Probe'
    Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', 'plugframe-probe')
    Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', 'plugframe-probe')
    Invoke-Step $plughost @('check', "target/bundles/$probe.vst3")
    Invoke-Step $plughost @('check', "target/bundles/$probe.clap")
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if ($env:AAX_SDK_DIR) {
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-probe')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-analysis')
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', 'plugframe-example-ducker')
    } else {
        Write-Output 'AAX_SDK_DIR is unset: skipping the AAX builds'
    }
    # The examples and the template, each package and its bundles' name: their VST3 and CLAP bundles, validated and
    # checked, which their own tests load.
    $examples = @(
        @('plugframe-example-gain', 'plugframe Gain'),
        @('plugframe-example-meter', 'plugframe Meter'),
        @('plugframe-example-lookahead', 'plugframe Lookahead'),
        @('plugframe-example-analysis', 'plugframe Clips'),
        @('plugframe-example-ducker', 'plugframe Ducker'),
        @('plugframe-example-presets', 'plugframe Presets'),
        @('plugframe-example-window', 'plugframe Window'),
        @('plugframe-template', 'My Effect')
    )
    foreach ($example in $examples) {
        $package, $name = $example
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', $package)
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', $package)
        Invoke-Step $plughost @('check', "target/bundles/$name.vst3")
        Invoke-Step $plughost @('check', "target/bundles/$name.clap")
    }
    Invoke-Step 'cargo' @('test', '--workspace', '--locked')
    Invoke-Step 'cargo' @('fmt', '--all', '--', '--check')
    Invoke-Step 'cargo' @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings')
    $env:RUSTDOCFLAGS = '-D warnings'
    Invoke-Step 'cargo' @('doc', '--workspace', '--no-deps', '--locked')
    Remove-Item Env:RUSTDOCFLAGS
    Invoke-Step 'cargo' @('deny', '--locked', '--all-features', 'check', 'licenses', 'bans', 'sources')
}
finally {
    Pop-Location
}
