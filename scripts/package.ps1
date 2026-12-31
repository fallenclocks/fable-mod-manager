# Build a local portable Windows archive. No download, signing or publishing.
[CmdletBinding()]
param([switch]$SkipBuild)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Stops when a file names a folder of the PC it was built on, such as C:\Users\<name>.
function Assert-NoLocalPath([string[]]$Files, [string[]]$Folders) {
    $latin1 = [Text.Encoding]::GetEncoding(28591)
    foreach ($file in $Files) {
        $content = $latin1.GetString([IO.File]::ReadAllBytes($file))
        foreach ($folder in $Folders) {
            foreach ($path in $folder, $folder.Replace('\', '/'), $folder.Replace('\', '\\')) {
                foreach ($encoding in [Text.Encoding]::UTF8, [Text.Encoding]::Unicode) {
                    $needle = $latin1.GetString($encoding.GetBytes($path))
                    if ($content.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                        throw "$(Split-Path -Leaf $file) contains a folder name of this PC. Package without -SkipBuild, and check the paths this script replaces."
                    }
                }
            }
        }
    }
}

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

    # Rust puts the paths of source files into the program, for crash messages. Here they would
    # name the Windows user, so they are replaced with short names.
    $sysroot = rustc --print sysroot
    if ($LASTEXITCODE -ne 0) { throw 'Could not find the Rust toolchain.' }
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $sources = Split-Path -Parent $framework
    # When more than one fits, rustc uses the last. The narrower folders come later.
    $renamed = @(@($env:USERPROFILE, 'home'), @($sources, 'src'), @($sysroot, 'rust'), @($cargoHome, 'cargo'))

    # A folder of its own, so that this never replaces the program of a normal build.
    $target = 'target/package'
    if (-not $SkipBuild) {
        $flags = $renamed | ForEach-Object { ConvertTo-Json "--remap-path-prefix=$($_[0])=$($_[1])" }
        New-Item -ItemType Directory -Force -Path $target | Out-Null
        # Cargo adds these to the flags in .cargo/config.toml. RUSTFLAGS would replace those.
        [IO.File]::WriteAllText((Join-Path (Get-Location) "$target/paths.toml"),
            "[target.x86_64-pc-windows-msvc]`nrustflags = [$($flags -join ', ')]`n")
        if ($env:RUSTFLAGS -or $env:CARGO_ENCODED_RUSTFLAGS) { throw 'Clear RUSTFLAGS before packaging.' }
        cargo build --release --locked --offline --bin fable-mod-manager --target-dir $target --config "$target/paths.toml"
        if ($LASTEXITCODE -ne 0) { throw 'Manager build failed.' }
    }
    $exe = "$target/release/fable-mod-manager.exe"
    # Windows PowerShell and Explorer read this too. It catches an old build with -SkipBuild.
    $built = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    if ($built -ne $version) { throw "The built program is version $built, not $version. Package without -SkipBuild." }
    python "$framework/scripts/release/check_pe_imports.py" --require-pdb --pdb-dir "$target/release" $exe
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
        Assert-NoLocalPath $files ($renamed | ForEach-Object { $_[0] })
        Compress-Archive -LiteralPath $files -DestinationPath $zip -CompressionLevel Optimal
        $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
        Set-Content -LiteralPath "$zip.sha256" -Value "$hash  $archive" -Encoding ascii
        # The program works on its own too. Its licenses are offered next to it.
        $program = Join-Path $stage 'fable-mod-manager.exe'
        $hash = (Get-FileHash -LiteralPath $program -Algorithm SHA256).Hash.ToLowerInvariant()
        Set-Content -LiteralPath "$program.sha256" -Value "$hash  fable-mod-manager.exe" -Encoding ascii
        Move-Item -LiteralPath $zip, "$zip.sha256", $program, "$program.sha256", $notices -Destination $dist -Force
        Write-Output "Created $dist\$archive, fable-mod-manager.exe and their .sha256 files"
    } finally {
        # Remove only the unique staging directory created under this run's dist folder.
        if ((Split-Path -Parent $work) -eq $dist) {
            Remove-Item -LiteralPath $work -Recurse -Force
        }
    }
} finally {
    Pop-Location
}
