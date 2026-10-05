<#
.SYNOPSIS
  Fetch Game Boy test ROMs into tools/tests (gitignored).

  - retrio/gb-test-roms       -> $OLIVE_TESTS_DIR/gb-test-roms   (blargg: cpu_instrs, instr_timing,
                                                                  mem_timing, dmg_sound, cgb_sound, ...)
  - Mooneye Test Suite build  -> $OLIVE_TESTS_DIR/mooneye        (gekkio.fi prebuilt release)
  - dmg-acid2 / cgb-acid2     -> $OLIVE_TESTS_DIR/acid2          (release ROMs + sources with reference PNGs)
  - LIJI32/SameSuite          -> $OLIVE_TESTS_DIR/samesuite      (sources; built with rgbds by build-samesuite.ps1)
  - robert/gameboy-doctor     -> $OLIVE_TESTS_DIR/gameboy-doctor (cpu_instrs truth logs for trace diffs)
  - rtc3test v004             -> $OLIVE_TESTS_DIR/rtc3test       (MBC3 clock tests)

.PARAMETER TestsDir
  Defaults to $env:OLIVE_TESTS_DIR, else <repo>/tools/tests.
#>
[CmdletBinding()]
param(
    [string]$TestsDir = $(if ($env:OLIVE_TESTS_DIR) { $env:OLIVE_TESTS_DIR } else { Join-Path $PSScriptRoot '..\tools\tests' })
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $TestsDir | Out-Null
$TestsDir = (Resolve-Path $TestsDir).Path

# Pinned versions: bump deliberately, then re-run the suite.
$Mooneye = 'mts-20260714-0944-31510e1'
$DmgAcid2 = 'v1.0'
$CgbAcid2 = 'v1.1'
$Rtc3Test = 'v004'

function Clone-OrPull($url, $dest) {
    if (Test-Path (Join-Path $dest '.git')) {
        Write-Host "updating $dest"
        git -C $dest pull -q --ff-only
    } else {
        Write-Host "cloning $url -> $dest"
        git clone -q --depth 1 $url $dest
    }
}

function Fetch($url, $dest) {
    if (-not (Test-Path $dest)) {
        Write-Host "downloading $url"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $dest
    }
}

Clone-OrPull 'https://github.com/retrio/gb-test-roms.git' (Join-Path $TestsDir 'gb-test-roms')
Clone-OrPull 'https://github.com/LIJI32/SameSuite.git' (Join-Path $TestsDir 'samesuite')
Clone-OrPull 'https://github.com/robert/gameboy-doctor.git' (Join-Path $TestsDir 'gameboy-doctor')

$mooneye = Join-Path $TestsDir 'mooneye'
if (-not (Test-Path (Join-Path $mooneye 'acceptance'))) {
    $tgz = Join-Path $TestsDir "$Mooneye.tar.gz"
    Fetch "https://gekkio.fi/files/mooneye-test-suite/$Mooneye/$Mooneye.tar.gz" $tgz
    tar -xzf $tgz -C $TestsDir
    Move-Item (Join-Path $TestsDir $Mooneye) $mooneye
    Remove-Item $tgz
}

$acid2 = Join-Path $TestsDir 'acid2'
New-Item -ItemType Directory -Force $acid2 | Out-Null
Fetch "https://github.com/mattcurrie/dmg-acid2/releases/download/$DmgAcid2/dmg-acid2.gb" (Join-Path $acid2 'dmg-acid2.gb')
Fetch "https://github.com/mattcurrie/cgb-acid2/releases/download/$CgbAcid2/cgb-acid2.gbc" (Join-Path $acid2 'cgb-acid2.gbc')
Clone-OrPull 'https://github.com/mattcurrie/dmg-acid2.git' (Join-Path $acid2 'dmg-src')
Clone-OrPull 'https://github.com/mattcurrie/cgb-acid2.git' (Join-Path $acid2 'cgb-src')

$rtc = Join-Path $TestsDir 'rtc3test'
New-Item -ItemType Directory -Force $rtc | Out-Null
Fetch "https://github.com/aaaaaa123456789/rtc3test/releases/download/$Rtc3Test/rtc3test.gb" (Join-Path $rtc 'rtc3test.gb')

Write-Host ""
Write-Host "done. set:  `$env:OLIVE_TESTS_DIR = `"$TestsDir`""
