# Build a local portable Windows archive. No download, signing or publishing.
[CmdletBinding()]
param([switch]$SkipBuild)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $framework = (Resolve-Path -LiteralPath '../fable-ext').Path
    # A package must come from the fable-ext commit this version was tested with.
    $pinned = (Get-Content -Raw -LiteralPath 'fable-ext.rev').Trim()
    $actual = git -C $framework rev-parse HEAD
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the commit of ../fable-ext.' }
    if ($actual -ne $pinned) {
        throw "../fable-ext is at $actual, but fable-ext.rev asks for $pinned. Check out that commit there, or update the pin (see README.md)."
    }
    $changes = git -C $framework status --porcelain --untracked-files=no
    if ($LASTEXITCODE -ne 0) { throw 'Could not check ../fable-ext for local changes.' }
    if ($changes) { throw '../fable-ext has uncommitted changes. Commit or stash them before packaging.' }
    $metadata = cargo metadata --locked --offline --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the manager version.' }
    $version = ($metadata | ConvertFrom-Json).packages[0].version
    $archive = "fable-mod-manager-v$version-win64.zip"

    if (-not $SkipBuild) {
        cargo build --release --locked --offline --bin fable-mod-manager --target-dir target
        if ($LASTEXITCODE -ne 0) { throw 'Manager build failed.' }
    }
    $exe = 'target/release/fable-mod-manager.exe'
    python "$framework/scripts/release/check_pe_imports.py" --require-pdb --pdb-dir target/release $exe
    if ($LASTEXITCODE -ne 0) { throw 'Windows binary or symbol verification failed.' }

    $dist = (New-Item -ItemType Directory -Force -Path 'target/dist').FullName
    $work = (New-Item -ItemType Directory -Path (Join-Path $dist ([guid]::NewGuid().ToString()))).FullName
    try {
        $stage = (New-Item -ItemType Directory -Path (Join-Path $work 'portable')).FullName
        Copy-Item -LiteralPath $exe, 'LICENSE', 'README.md', "$framework/LICENSE-MIT", "$framework/LICENSE-MPL-2.0",
            "$framework/THIRD-PARTY.md", "$framework/third_party/vendored-c-libraries.txt" -Destination $stage

        $notices = Join-Path $stage 'THIRD-PARTY-NOTICES.html'
        cargo about generate --locked --offline --target x86_64-pc-windows-msvc `
            --config "$framework/about.toml" "$framework/about.hbs" -o $notices
        if ($LASTEXITCODE -ne 0 -or (Get-Item -LiteralPath $notices).Length -eq 0) {
            throw 'Third-party notice generation failed.'
        }

        $zip = Join-Path $work $archive
        $files = (Get-ChildItem -LiteralPath $stage -File).FullName
        Compress-Archive -LiteralPath $files -DestinationPath $zip -CompressionLevel Optimal
        $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
        Set-Content -LiteralPath "$zip.sha256" -Value "$hash  $archive" -Encoding ascii
        Move-Item -LiteralPath $zip, "$zip.sha256" -Destination $dist -Force
        Write-Output "Created $dist\$archive and $archive.sha256"
    } finally {
        # Remove only the unique staging directory created under this run's dist folder.
        if ((Split-Path -Parent $work) -eq $dist) {
            Remove-Item -LiteralPath $work -Recurse -Force
        }
    }
} finally {
    Pop-Location
}
