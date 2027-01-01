# Long-lived Windows toolchain for Fable Mod Manager.
# Pins: Visual Studio Build Tools 17.14.47, rustup 1.29.4, Rust 1.101.0 MSVC.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$VsVersion = '17.14.47'
$RustupVersion = '1.29.4'
$RustVersion = '1.101.0'
$RustHost = 'x86_64-pc-windows-msvc'
$CargoBin = Join-Path $env:USERPROFILE '.cargo\bin'

function Test-IsAdmin {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Add-CargoBinToPath {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ([string]::IsNullOrEmpty($userPath)) { $userPath = '' }
    $parts = @($userPath -split ';' | Where-Object { $_ -and $_.Trim() -ne '' })
    if ($parts -notcontains $CargoBin) {
        $newPath = if ($userPath) { "$CargoBin;$userPath" } else { $CargoBin }
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    }
    $machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    if ([string]::IsNullOrEmpty($machinePath)) { $machinePath = '' }
    $machineParts = @($machinePath -split ';' | Where-Object { $_ -and $_.Trim() -ne '' })
    if ($machineParts -notcontains $CargoBin) {
        $updatedMachine = if ($machinePath) { "$CargoBin;$machinePath" } else { $CargoBin }
        if (Test-IsAdmin) {
            [Environment]::SetEnvironmentVariable('Path', $updatedMachine, 'Machine')
        } else {
            $scriptPath = Join-Path $env:TEMP 'fmm-set-machine-path.ps1'
            Set-Content -LiteralPath $scriptPath -Value "[Environment]::SetEnvironmentVariable('Path', '$updatedMachine', 'Machine')" -Encoding ASCII
            $p = Start-Process -FilePath 'powershell.exe' -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $scriptPath -Verb RunAs -Wait -PassThru
            if ($p.ExitCode -ne 0) { throw "Could not add $CargoBin to the machine PATH." }
        }
    }
    if ($env:Path -notlike "*$CargoBin*") {
        $env:Path = "$CargoBin;$env:Path"
    }
}

function Get-VsWhere {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path -LiteralPath $vswhere) { return $vswhere }
    return $null
}

function Test-MsvcReady {
    $vswhere = Get-VsWhere
    if (-not $vswhere) { return $false }
    $installPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($installPath)) { return $false }
    $kitsBin = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    if (-not (Test-Path -LiteralPath $kitsBin)) { return $false }
    $rc = Get-ChildItem -LiteralPath $kitsBin -Directory -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName 'x64\rc.exe' } |
        Where-Object { Test-Path -LiteralPath $_ } |
        Select-Object -First 1
    return [bool]$rc
}

function Install-BuildTools {
    if (Test-MsvcReady) {
        Write-Host "MSVC toolchain and Windows SDK already present."
        return
    }

    $wingetArgs = @(
        'install',
        '--id', 'Microsoft.VisualStudio.2022.BuildTools',
        '--exact',
        '--version', $VsVersion,
        '--accept-package-agreements',
        '--accept-source-agreements',
        '--disable-interactivity',
        '--override', '--wait --quiet --norestart --nocache --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
    )

    if (Test-IsAdmin) {
        & winget @wingetArgs
        if ($LASTEXITCODE -ne 0) {
            throw "winget Visual Studio Build Tools install failed with exit code $LASTEXITCODE"
        }
    } else {
        $argList = ($wingetArgs | ForEach-Object {
            if ($_ -match '\s') { '"' + $_ + '"' } else { $_ }
        }) -join ' '
        $p = Start-Process -FilePath 'winget.exe' -ArgumentList $argList -Verb RunAs -Wait -PassThru
        if ($p.ExitCode -ne 0) {
            throw "elevated winget Visual Studio Build Tools install failed with exit code $($p.ExitCode)"
        }
    }

    if (-not (Test-MsvcReady)) {
        throw 'Visual Studio C++ Build Tools or the Windows SDK (rc.exe) is still missing after install.'
    }
}

function Install-Rust {
    Add-CargoBinToPath
    $rustup = Join-Path $CargoBin 'rustup.exe'
    $needRustup = -not (Test-Path -LiteralPath $rustup)
    if (-not $needRustup) {
        $current = & $rustup --version
        if ($LASTEXITCODE -ne 0 -or ($current -notmatch [regex]::Escape($RustupVersion))) {
            $needRustup = $true
        }
    }

    if ($needRustup) {
        $installer = Join-Path $env:TEMP "rustup-init-$RustupVersion.exe"
        $url = "https://static.rust-lang.org/rustup/archive/$RustupVersion/$RustHost/rustup-init.exe"
        Write-Host "Downloading $url"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $installer
        & $installer -y --default-toolchain $RustVersion --default-host $RustHost --profile default --no-modify-path
        if ($LASTEXITCODE -ne 0) { throw "rustup-init failed with exit code $LASTEXITCODE" }
        Add-CargoBinToPath
    }

    $rustup = Join-Path $CargoBin 'rustup.exe'
    & $rustup toolchain install "$RustVersion-$RustHost" --profile default
    if ($LASTEXITCODE -ne 0) { throw "rustup toolchain install failed with exit code $LASTEXITCODE" }
    & $rustup default "$RustVersion-$RustHost"
    if ($LASTEXITCODE -ne 0) { throw "rustup default failed with exit code $LASTEXITCODE" }
    & $rustup component add clippy rustfmt --toolchain "$RustVersion-$RustHost"
    if ($LASTEXITCODE -ne 0) { throw "rustup component add failed with exit code $LASTEXITCODE" }

    Add-CargoBinToPath
    $rustcVersion = & (Join-Path $CargoBin 'rustc.exe') --version
    if ($LASTEXITCODE -ne 0) { throw 'rustc is not available after install.' }
    if ($rustcVersion -notmatch [regex]::Escape($RustVersion)) {
        throw "Expected rustc $RustVersion, got: $rustcVersion"
    }
    Write-Host $rustcVersion
}

Install-BuildTools
Install-Rust
Write-Host 'baseInstall complete.'
