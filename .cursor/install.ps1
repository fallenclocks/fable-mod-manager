# Idempotent repository bootstrap: sibling fable-ext checkout, cargo fetch, warm build cache.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = 'C:\agent\repos\fable-mod-manager'
$FrameworkRoot = 'C:\agent\repos\fable-ext'
$FrameworkUrl = 'https://github.com/fallenclocks/fable-ext.git'
$CargoBin = Join-Path $env:USERPROFILE '.cargo\bin'

if (-not (Test-Path -LiteralPath $RepoRoot)) {
    throw "Repository checkout is missing at $RepoRoot"
}
Set-Location -LiteralPath $RepoRoot

if ($env:Path -notlike "*$CargoBin*") {
    $env:Path = "$CargoBin;$env:Path"
}

$revFile = Join-Path $RepoRoot 'fable-ext.rev'
if (-not (Test-Path -LiteralPath $revFile)) {
    throw 'fable-ext.rev is missing.'
}
$pinned = (Get-Content -Raw -LiteralPath $revFile).Trim()
if ($pinned -notmatch '^[0-9a-f]{40}$') {
    throw "fable-ext.rev must hold one full commit id, got '$pinned'."
}

if (-not (Test-Path -LiteralPath (Join-Path $FrameworkRoot '.git'))) {
    if (Test-Path -LiteralPath $FrameworkRoot) {
        throw "$FrameworkRoot exists but is not a git checkout."
    }
    git clone --filter=blob:none $FrameworkUrl $FrameworkRoot
    if ($LASTEXITCODE -ne 0) { throw "git clone of fable-ext failed with exit code $LASTEXITCODE" }
}

git -C $FrameworkRoot fetch --no-tags origin $pinned
if ($LASTEXITCODE -ne 0) {
    git -C $FrameworkRoot fetch --no-tags origin
    if ($LASTEXITCODE -ne 0) { throw "git fetch of fable-ext failed with exit code $LASTEXITCODE" }
}

git -C $FrameworkRoot switch --detach $pinned
if ($LASTEXITCODE -ne 0) { throw "Could not check out fable-ext $pinned" }

$actual = (git -C $FrameworkRoot rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0) { throw 'Could not read the fable-ext commit.' }
if ($actual -ne $pinned) {
    throw "fable-ext is at $actual, expected $pinned"
}

cargo fetch --locked
if ($LASTEXITCODE -ne 0) { throw "cargo fetch --locked failed with exit code $LASTEXITCODE" }

# Compile the workspace and tests so later agent builds start from a warm cache.
cargo test --locked --workspace --no-run
if ($LASTEXITCODE -ne 0) { throw "cargo test --locked --workspace --no-run failed with exit code $LASTEXITCODE" }

Write-Host "install complete. fable-ext $pinned"
