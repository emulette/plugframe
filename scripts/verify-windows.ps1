#requires -Version 7.0
# Windows counterpart of verify-macos.sh: installs plughost's command, which checks the bundles and is the
# helper the bundle tests load them with, builds the probes' bundles (and, given the AAX SDK, their AAX) and the
# examples' and the templates' VST3 and CLAP bundles, runs the format validators and `plughost check` on them, builds
# the editor without egui's fonts, then every test, formatting, Clippy, documentation and dependency check.
# Stops at the first failure, and at a warning of `plughost check`.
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
    $plughostVersion = '0.3.1'
    $plughost = Join-Path $root 'target/plughost/bin/plughost.exe'
    Invoke-Step 'cargo' @('install', '--locked', '--quiet', 'plughost-cli', '--version', $plughostVersion, '--root', 'target/plughost')
    function Invoke-Check {
        param([string[]]$Arguments)
        Invoke-Step 'python' (@('scripts/plughost_check.py', $plughost) + $Arguments)
    }
    # The states the probe's 0.1.0 saved, which each format's check restores into the probe.
    $states = 'tools/probe/tests/it/states/0.1.0'
    # The probe, which has every feature: every format and every check.
    $probe = 'plugframe Probe'
    Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', 'plugframe-probe')
    Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', 'plugframe-probe')
    Invoke-Check @('--state', "$states/vst3.state", "target/bundles/$probe.vst3")
    Invoke-Check @('--state', "$states/clap.state", "target/bundles/$probe.clap")
    # The MIDI effect, instrument and MIDI-controlled effect probes, each package and its bundles' name.
    $probes = @(
        @('plugframe-probe-midi', 'plugframe Probe MIDI'),
        @('plugframe-probe-instrument', 'plugframe Probe Instrument'),
        @('plugframe-probe-wide', 'plugframe Probe Wide')
    )
    foreach ($other in $probes) {
        $package, $name = $other
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', $package)
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', $package)
        if ($package -eq 'plugframe-probe-midi') {
            Write-Output "plughost check asks for stereo main buses, which the VST3 and the CLAP plugin have none of: skipping it for $name"
        } else {
            Invoke-Check @("target/bundles/$name.vst3")
            Invoke-Check @("target/bundles/$name.clap")
        }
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
    # The examples and the templates, each package and its bundles' name: their VST3 and CLAP bundles, validated and
    # checked, which their own tests load.
    $examples = @(
        @('plugframe-example-gain', 'plugframe Gain'),
        @('plugframe-example-meter', 'plugframe Meter'),
        @('plugframe-example-lookahead', 'plugframe Lookahead'),
        @('plugframe-example-analysis', 'plugframe Clips'),
        @('plugframe-example-ducker', 'plugframe Ducker'),
        @('plugframe-example-presets', 'plugframe Presets'),
        @('plugframe-example-window', 'plugframe Window'),
        @('plugframe-example-synth', 'plugframe Synth'),
        @('plugframe-template', 'My Effect'),
        @('plugframe-template-instrument', 'My Instrument')
    )
    foreach ($example in $examples) {
        $package, $name = $example
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', $package)
        Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', $package)
        Invoke-Check @("target/bundles/$name.vst3")
        Invoke-Check @("target/bundles/$name.clap")
    }
    # The MIDI effect, which has no audio for `plughost check` to process: its bundles, validated, which its own tests
    # load with the synth's.
    Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle', '--package', 'plugframe-example-chords')
    Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'validate', '--package', 'plugframe-example-chords')
    # The editor without egui's fonts, as a plugin that sets its own builds it.
    Invoke-Step 'cargo' @('clippy', '--package', 'plugframe-ui', '--no-default-features', '--all-targets', '--locked', '--', '-D', 'warnings')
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
