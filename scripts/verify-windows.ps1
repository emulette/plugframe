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

# The entry points of the library in the VST3 and CLAP bundles, and those of the AAX plugin.
$libraryExports = 'GetPluginFactory', 'InitDll', 'ExitDll', 'clap_entry'
$aaxExports = 'ACFRegisterPlugin', 'ACFRegisterComponent', 'ACFGetClassFactory', 'ACFCanUnloadNow', 'ACFStartup',
    'ACFShutdown', 'ACFGetSDKVersion'

# The binary exports the formats' entry points alone, as dumpbin, of Visual Studio's C++ tools, lists them.
function Assert-Exports {
    param([string]$Binary, [string[]]$EntryPoints)
    Write-Output "> the exports of $Binary"
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
    if (-not $dumpbin) { throw "dumpbin is not found: install Visual Studio's C++ tools" }
    $exported = (& $dumpbin '/nologo' '/exports' $Binary |
        Select-String '^\s+\d+\s+[0-9A-F]+\s+[0-9A-F]+\s+(\S+)' |
        ForEach-Object { $_.Matches[0].Groups[1].Value } |
        Sort-Object) -join ' '
    $expected = ($EntryPoints | Sort-Object) -join ' '
    if ($exported -ne $expected) { throw "$Binary exports $exported, where it is to export $expected" }
}

# No byte of a release build's binary names the workspace, cargo's home folder or the AAX SDK, with either separator.
function Assert-NoPaths {
    param([string]$Binary)
    Write-Output "> the paths in $Binary"
    # A character for a byte, so that the bytes are searched as text.
    $held = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes((Join-Path $root $Binary)))
    $cargoHome = $env:CARGO_HOME ? $env:CARGO_HOME : (Join-Path $env:USERPROFILE '.cargo')
    foreach ($folder in (@($root, $cargoHome, $env:AAX_SDK_DIR) | Where-Object { $_ })) {
        foreach ($path in @($folder.Replace('/', '\'), $folder.Replace('\', '/'))) {
            $bytes = [Text.Encoding]::Latin1.GetString([Text.Encoding]::UTF8.GetBytes($path))
            if ($held.Contains($bytes, [StringComparison]::OrdinalIgnoreCase)) { throw "$Binary holds the path $path" }
        }
    }
}

# The symbols kept of a release build are the binary's: the .pdb it names by its GUID.
function Assert-Symbols {
    param([string]$Binary, [string]$Symbols)
    Write-Output "> the symbols of $Binary"
    $latin = [Text.Encoding]::Latin1
    $held = $latin.GetString([IO.File]::ReadAllBytes((Join-Path $root $Binary)))
    # A CodeView record: RSDS, the GUID's 16 bytes, the age's 4 and the file's name.
    if ($held -notmatch '(?s)RSDS(.{16}).{4}[^\0]+\.pdb\0') { throw "$Binary names no .pdb" }
    $guid = $Matches[1]
    $kept = $latin.GetString([IO.File]::ReadAllBytes((Join-Path $root $Symbols)))
    if (-not $kept.Contains($guid, [StringComparison]::Ordinal)) { throw "$Symbols is not of $Binary" }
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
    Assert-Exports 'target/bundles/plugframe Probe.clap' $libraryExports
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if ($env:AAX_SDK_DIR) {
        foreach ($package in ($packages | Where-Object { $_.Words -contains 'aax' })) {
            Invoke-Step 'cargo' @('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax', '--package', $package.Package)
        }
        Assert-Exports 'target/bundles/plugframe Probe.aaxplugin/Contents/x64/plugframe Probe.aaxplugin' $aaxExports
    } else {
        Write-Output 'AAX_SDK_DIR is unset: skipping the AAX builds'
    }
    # A release build of an example's bundles, AAX among them given the SDK, as a plugin ships them.
    $gain = @('--release', '--package', 'plugframe-example-gain')
    Invoke-Step 'cargo' (@('run', '--locked', '--package', 'cargo-plugframe', '--', 'bundle') + $gain)
    Assert-Exports 'target/bundles/plugframe Gain.clap' $libraryExports
    Assert-NoPaths 'target/bundles/plugframe Gain.clap'
    if ($env:AAX_SDK_DIR) {
        Invoke-Step 'cargo' (@('run', '--locked', '--package', 'cargo-plugframe', '--', 'aax') + $gain)
        $aax = 'target/bundles/plugframe Gain.aaxplugin/Contents/x64/plugframe Gain.aaxplugin'
        Assert-Exports $aax $aaxExports
        Assert-NoPaths $aax
        Assert-Symbols $aax 'target/symbols/aax/plugframe Gain.pdb'
    }
    # After the AAX build, which has cargo write another .pdb in place of the one of these bundles.
    Assert-Symbols 'target/bundles/plugframe Gain.clap' 'target/symbols/bundle/plugframe_example_gain.pdb'
    Invoke-Step 'cargo' @('test', '--workspace', '--locked')
    Invoke-Step 'cargo' @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings')
}
finally {
    $env:CARGO_TARGET_DIR = $configuredTarget
    Pop-Location
}
