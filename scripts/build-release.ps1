# Build a native Windows x64 EXE, audit its imports, and smoke test a clean fixture.
# No changes are made to the user's game installation.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$target = 'x86_64-pc-windows-msvc'

function Assert-Exit([string]$step) {
    if ($LASTEXITCODE -ne 0) {
        throw "$step failed (exit $LASTEXITCODE). No new release has been approved."
    }
}

function Find-Dumpbin {
    $command = Get-Command dumpbin.exe -ErrorAction SilentlyContinue
    if ($null -ne $command) {
        return $command.Source
    }
    $vswhere = Join-Path "${env:ProgramFiles(x86)}" 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) {
        throw 'MSVC dumpbin not found. Install Visual Studio Build Tools with Desktop development with C++.'
    }
    $install = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    Assert-Exit 'Find Visual Studio'
    if ([string]::IsNullOrWhiteSpace($install)) {
        throw 'MSVC x64/x86 build tools not found.'
    }
    $tools = Join-Path $install 'VC\Tools\MSVC'
    foreach ($entry in (Get-ChildItem -LiteralPath $tools -Directory | Sort-Object { [version]$_.Name } -Descending)) {
        $candidate = Join-Path $entry.FullName 'bin\Hostx64\x64\dumpbin.exe'
        if (Test-Path -LiteralPath $candidate) {
            return $candidate
        }
    }
    throw 'The installed MSVC tools do not contain x64 dumpbin.exe.'
}

function Assert-X64Executable([string]$path) {
    $stream = [System.IO.File]::OpenRead($path)
    $reader = New-Object System.IO.BinaryReader($stream)
    try {
        if ($reader.ReadUInt16() -ne 0x5A4D) { throw 'Missing MZ signature.' }
        $stream.Position = 0x3C
        $peOffset = $reader.ReadUInt32()
        $stream.Position = $peOffset
        if ($reader.ReadUInt32() -ne 0x00004550) { throw 'Missing PE signature.' }
        if ($reader.ReadUInt16() -ne 0x8664) { throw 'Executable is not native Windows x64.' }
    } finally {
        $reader.Dispose()
        $stream.Dispose()
    }
}

function Assert-Imports([string]$path) {
    $dumpbin = Find-Dumpbin
    $output = & $dumpbin /nologo /dependents $path
    Assert-Exit 'Inspect native dependencies'
    $dependencies = @(
        foreach ($line in $output) {
            if ($line -match '^\s*([A-Za-z0-9_.-]+\.dll)\s*$') { $Matches[1] }
        }
    )
    if ($dependencies.Count -eq 0) {
        throw 'No DLL import list was recognized; audit manually with dumpbin.'
    }
    foreach ($dll in ($dependencies | Sort-Object -Unique)) {
        Write-Host "Import: $dll"
        if ($dll -match '^(SDL.*|VCRUNTIME.*|MSVCP.*|MSVCR.*|libgcc.*|libstdc\+\+.*|libwinpthread.*|CONCRT.*)\.dll$') {
            throw "Unexpected non-system runtime dependency: $dll"
        }
        # Windows 10/11 API-set contracts are supplied by the OS.
        if ($dll -notmatch '^(api|ext)-ms-win-' -and
            $dll -notmatch '^api-ms-win-crt-' -and
            -not (Test-Path -LiteralPath (Join-Path "$env:SystemRoot\System32" $dll))) {
            throw "Unresolved system dependency: $dll"
        }
    }
}

function Test-Standalone([string]$exe) {
    $fixture = Join-Path ([System.IO.Path]::GetTempPath()) ('CustomEngine-smoke-' + [guid]::NewGuid().ToString('N'))
    $oldVideo = $env:SDL_VIDEODRIVER
    $oldLocal = $env:LOCALAPPDATA
    $fixtureExe = Join-Path $fixture 'CustomEngine.exe'
    $game = Join-Path $fixture 'fixture-game'
    $other = Join-Path $fixture 'unrelated-working-directory'
    New-Item -ItemType Directory -Path $fixture -Force | Out-Null
    try {
        foreach ($folder in @('data','font','chars','stages','sound')) {
            New-Item -ItemType Directory -Path (Join-Path $game $folder) -Force | Out-Null
        }
        foreach ($file in @('mugen.cfg','system.def','select.def','fight.def')) {
            Set-Content -LiteralPath (Join-Path $game "data\$file") -Value '; original empty test fixture' -Encoding ASCII
        }
        $fixtureExe = Join-Path $game 'CustomEngine.exe'
        Copy-Item -LiteralPath $exe -Destination $fixtureExe
        New-Item -ItemType Directory -Path $other -Force | Out-Null
        $env:LOCALAPPDATA = Join-Path $fixture 'app-state'
        $env:SDL_VIDEODRIVER = 'dummy'
        Push-Location -LiteralPath $other
        try {
            $inspect = & $fixtureExe --inspect
            Assert-Exit 'Standalone content-root inspection'
            if (($inspect -join "`n") -notmatch 'Found 9/9 expected paths') {
                throw 'EXE-relative content discovery failed.'
            }
            $first = & $fixtureExe --headless-ticks 600
            Assert-Exit 'Headless deterministic smoke test'
            $second = & $fixtureExe --headless-ticks 600
            Assert-Exit 'Repeat deterministic smoke test'
            if (($first -join "`n") -ne ($second -join "`n")) { throw 'Headless traces differ.' }
            & $fixtureExe --diagnostic --software --smoke-frames 8
            Assert-Exit 'Standalone SDL dummy video smoke test'
            if ((Get-ChildItem -LiteralPath $game -File -Recurse).Count -ne 5) {
                throw 'Unexpected files were written to the fixture game folder.'
            }
        } finally {
            Pop-Location
        }
    } finally {
        $env:SDL_VIDEODRIVER = $oldVideo
        $env:LOCALAPPDATA = $oldLocal
        Remove-Item -LiteralPath $fixture -Recurse -Force
    }
}

Push-Location -LiteralPath $root
try {
    if (-not (Get-Command cmake.exe -ErrorAction SilentlyContinue)) {
        throw 'CMake not on PATH; install it and restart VS Code.'
    }
    & cargo build --release --locked --target $target --target-dir (Join-Path $root 'target')
    Assert-Exit 'Cargo release build'
    $built = Join-Path $root "target\$target\release\custom-engine.exe"
    if (-not (Test-Path -LiteralPath $built)) { throw 'Expected release EXE does not exist.' }
    Assert-X64Executable $built
    Assert-Imports $built
    Test-Standalone $built
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Path $dist -Force | Out-Null
    $release = Join-Path $dist 'CustomEngine.exe'
    Copy-Item -LiteralPath $built -Destination $release -Force
    Write-Host "Verified build artifact: $release"
    Get-FileHash -LiteralPath $release -Algorithm SHA256 | Format-List
    Write-Host 'Copy only CustomEngine.exe into your existing content folder. Real-window, input and GPU validation on Windows remains required.'
} finally {
    Pop-Location
}
