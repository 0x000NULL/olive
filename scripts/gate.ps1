<#
.SYNOPSIS
  The local gate, run before every commit until the self-hosted runners exist:
  the whole test suite with the test ROMs required, clippy, and the two iOS builds of olive-ffi.

.PARAMETER NoIos
  Skip the aarch64-apple-ios / -sim builds (they need `rustup target add`).
#>
[CmdletBinding()]
param([switch]$NoIos)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..')
Push-Location $root
try {
    if (-not $env:OLIVE_TESTS_DIR) { $env:OLIVE_TESTS_DIR = Join-Path $root 'tools\tests' }
    $env:OLIVE_TESTS_REQUIRED = '1'

    Write-Host '== cargo test --workspace --release'
    cargo test --workspace --release
    if ($LASTEXITCODE -ne 0) { throw 'cargo test failed' }

    Write-Host '== cargo clippy --workspace --all-targets'
    cargo clippy --workspace --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'clippy failed' }

    if (-not $NoIos) {
        foreach ($t in 'aarch64-apple-ios', 'aarch64-apple-ios-sim') {
            Write-Host "== cargo build -p olive-ffi --target $t"
            cargo build -p olive-ffi --target $t
            if ($LASTEXITCODE -ne 0) { throw "olive-ffi build for $t failed" }
        }
    }
    Write-Host 'gate: green'
} finally {
    Pop-Location
}
