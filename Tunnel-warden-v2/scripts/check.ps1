$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    cargo fmt --all -- --check
    if ($LASTEXITCODE) { throw 'cargo fmt failed' }
    cargo check --workspace
    if ($LASTEXITCODE) { throw 'cargo check failed' }
    cargo test --workspace
    if ($LASTEXITCODE) { throw 'cargo test failed' }
    cargo clippy --workspace --all-targets -- -D warnings
    if ($LASTEXITCODE) { throw 'cargo clippy failed' }
    & ./scripts/verify-boundaries.ps1
    python scripts/verify-vendor.py
    if ($LASTEXITCODE) { throw 'Oryxis source/patch verification failed' }
} finally { Pop-Location }
