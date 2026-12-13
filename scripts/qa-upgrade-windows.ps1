#Requires -Version 7.0
# Run in a disposable, interactive Windows account. Inno Setup registers a per-user
# uninstaller and Start menu shortcut even when the install directory is temporary.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PreviousInstaller,
    [Parameter(Mandatory)][string]$CandidateInstaller,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$PreviousVersion,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$CandidateVersion,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$PreviousSha256,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$CandidateSha256
)

$ErrorActionPreference = 'Stop'
$hosted = $env:GITHUB_ACTIONS -ceq 'true' -and $env:RUNNER_ENVIRONMENT -ceq 'github-hosted'
if (-not $IsWindows -or -not [Environment]::Is64BitProcess -or (-not $hosted -and -not [Environment]::UserInteractive)) {
    throw 'Use 64-bit PowerShell in an interactive Windows test account.'
}
if ([version]$CandidateVersion -le [version]$PreviousVersion) { throw 'Expected a newer candidate.' }

$uninstallKey = 'Microsoft\Windows\CurrentVersion\Uninstall\{9B959691-9A96-4F78-9B17-90410427BD0F}_is1'
$registration = "HKCU:\Software\$uninstallKey"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Explorie'
foreach ($path in @(
    $registration, "HKLM:\Software\$uninstallKey", "HKLM:\Software\WOW6432Node\$uninstallKey",
    'HKCU:\Software\Explorie\FolderOpenHandler',
    'HKCU:\Software\Classes\Directory\shell\Explorie',
    'HKCU:\Software\Classes\Directory\Background\shell\Explorie',
    'HKCU:\Software\Classes\Drive\shell\Explorie',
    "$env:APPDATA\Explorie", "$env:LOCALAPPDATA\Explorie", "$env:LOCALAPPDATA\Programs\Explorie", $shortcut
)) {
    if (Test-Path -LiteralPath $path) { throw "Existing Explorie state at $path. Use a clean account." }
}
function Read-Default($Path) {
    if (Test-Path -LiteralPath $Path) { return (Get-Item -LiteralPath $Path).GetValue('') }
    return $null
}
$original = @{}
foreach ($kind in 'Directory', 'Drive', 'Directory\Background') {
    $original[$kind] = Read-Default "HKCU:\Software\Classes\$kind\shell"
    if ($original[$kind] -eq 'Explorie') { throw "Existing Explorie handler for $kind." }
}
if (Get-Process -Name Explorie,explorie-gpui -ErrorAction SilentlyContinue) {
    throw 'Explorie is already running.'
}

function Copy-Installer($Source, $Version, $Digest) {
    if (-not [IO.Path]::IsPathFullyQualified($Source)) { throw 'Installer paths must be absolute.' }
    $copy = Join-Path $root "explorie-$Version-windows-x64-setup-unsigned.exe"
    Copy-Item -LiteralPath $Source -Destination $copy
    if ((Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash -ne $Digest) {
        throw "Wrong SHA-256 for $Source."
    }
    return $copy
}

function Assert-Version($Version) {
    $binary = (Get-Item -LiteralPath $app).VersionInfo.ProductVersion
    $registered = Get-ItemPropertyValue -LiteralPath $registration -Name DisplayVersion
    if ($binary -ne $Version -or $registered -ne $Version) {
        throw "Expected $Version. Executable reports $binary and installer reports $registered."
    }
}

function Wait-ForApp {
    for ($i = 0; $i -lt 120; $i++) {
        $running = Get-Process -Name Explorie -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $app -and $_.MainWindowHandle -ne 0 -and $_.Responding }
        if ($running -and (Test-Path -LiteralPath $settingsPath)) {
            $marker = Get-Content -LiteralPath $markerPath -Raw | ConvertFrom-Json
            if ($marker.pid -ne $running.Id) { throw 'App did not use the isolated profile.' }
            return $running
        }
        Start-Sleep -Milliseconds 250
    }
    throw "No responsive window and settings for $app."
}

function Close-App($Process) {
    if (-not $Process.HasExited) { $null = $Process.CloseMainWindow() }
    if (-not $Process.WaitForExit(15000) -or (Test-Path -LiteralPath $markerPath)) {
        throw 'Explorie failed to exit cleanly.'
    }
}

function Assert-FolderHandler([bool]$Enabled) {
    if ((Test-Path -LiteralPath 'HKCU:\Software\Explorie\FolderOpenHandler') -ne $Enabled) {
        throw 'Folder handler backup was not created or removed as expected.'
    }
    foreach ($kind in $original.Keys) {
        $shell = "HKCU:\Software\Classes\$kind\shell"
        $background = $kind -eq 'Directory\Background'
        $expected = if ($Enabled -and -not $background) { 'Explorie' } else { $original[$kind] }
        if (-not [object]::Equals((Read-Default $shell), $expected)) { throw "Wrong default for $kind." }
        if ($Enabled) {
            $arg = if ($background) { '%V' } else { '%1' }
            if ((Read-Default "$shell\Explorie\command") -ne ('"{0}" "{1}"' -f $app, $arg)) {
                throw "Incorrect Explorie route for $kind."
            }
        } elseif (Test-Path -LiteralPath "$shell\Explorie") { throw "Leftover Explorie verb for $kind." }
    }
}

$root = Join-Path ([IO.Path]::GetTempPath()) "explorie-upgrade-$([guid]::NewGuid())"
$install = Join-Path $root 'installed'
$app = Join-Path $install 'Explorie.exe'
$uninstaller = Join-Path $install 'unins000.exe'
$repair = $null
$oldConfig = $env:EXPLORIE_TEST_CONFIG_DIR
$settingsPath = Join-Path $root 'profile\settings-v1.json'
$markerPath = Join-Path $root 'profile\runtime-dirty-v1.json'
$silent = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
New-Item -ItemType Directory -Path $root | Out-Null
try {
    $previous = Copy-Installer $PreviousInstaller $PreviousVersion $PreviousSha256
    $payload = Copy-Installer $CandidateInstaller $CandidateVersion $CandidateSha256
    $env:EXPLORIE_TEST_CONFIG_DIR = Split-Path $settingsPath
    $setup = Start-Process -FilePath $previous -ArgumentList ($silent + ('/DIR="{0}"' -f $install)) -PassThru -Wait
    if ($setup.ExitCode -ne 0) { throw "Previous installation failed with $($setup.ExitCode)." }
    Assert-Version $PreviousVersion

    Start-Process -FilePath $app -WorkingDirectory $root
    Close-App (Wait-ForApp)
    $settings = Get-Content -LiteralPath $settingsPath -Raw | ConvertFrom-Json
    $settings.view.sidebarWidth = 247
    $settings.appearance.reduceMotion = $true
    $settings | ConvertTo-Json -Depth 32 | Set-Content -LiteralPath $settingsPath -Encoding utf8NoBOM
    Start-Process -FilePath $app -WorkingDirectory $root
    $old = Wait-ForApp

    # Match WINDOWS_INSTALLER_ARGUMENTS and the old app's exit after spawning
    # setup. Wait only for setup since the relaunched app is its child.
    $arguments = @('/SP-', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CLOSEAPPLICATIONS', '/RELAUNCHEXPLORIE')
    $update = Start-Process -FilePath $payload -ArgumentList $arguments -PassThru
    try { Close-App $old } finally { $update.WaitForExit() }
    if ($update.ExitCode -ne 0) { throw "Update failed with $($update.ExitCode)." }
    $reopened = Wait-ForApp
    Assert-Version $CandidateVersion
    for ($i = 0; $i -lt 120 -and (Test-Path -LiteralPath $payload); $i++) { Start-Sleep -Milliseconds 250 }
    if (Test-Path -LiteralPath $payload) { throw 'Update left its downloaded installer behind.' }
    Close-App $reopened
    $saved = Get-Content -LiteralPath $settingsPath -Raw | ConvertFrom-Json
    if ($saved.view.sidebarWidth -ne 247 -or $saved.appearance.reduceMotion -ne $true) {
        throw 'The previous settings did not survive the upgrade.'
    }
    node (Join-Path $PSScriptRoot 'qa-session.mjs') $app $CandidateVersion
    if ($LASTEXITCODE -ne 0) { throw 'Packaged session smoke failed.' }
    if ($hosted) {
        # Retain a helper outside the install directory in case uninstall fails to restore the handler.
        $repair = Join-Path $root 'restore.exe'
        Copy-Item -LiteralPath $app -Destination $repair
        foreach ($action in 'register', 'unregister', 'register') {
            $command = Start-Process -FilePath $app -ArgumentList ("--{0}-folder-handler" -f $action) -Wait -PassThru
            if ($command.ExitCode -ne 0) { throw "Folder handler $action failed." }
            Assert-FolderHandler ($action -eq 'register')
        }
    }
} finally {
    $env:EXPLORIE_TEST_CONFIG_DIR = $oldConfig
    Get-Process -Name Explorie -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $app } | Stop-Process -Force
    try {
        if (Test-Path -LiteralPath $uninstaller) {
            $remove = Start-Process -FilePath $uninstaller -ArgumentList $silent -Wait -PassThru
            if ($remove.ExitCode -ne 0) { throw "Uninstall failed with $($remove.ExitCode)." }
        }
        if ($hosted) { Assert-FolderHandler $false }
    } catch {
        if ($hosted -and $repair -and (Test-Path -LiteralPath $repair)) {
            Start-Process -FilePath $repair -ArgumentList '--unregister-folder-handler' -Wait
            Assert-FolderHandler $false
        }
        throw
    }
    if ((Test-Path -LiteralPath $app) -or (Test-Path -LiteralPath $registration) -or
        (Test-Path -LiteralPath "$shortcut\Explorie.lnk")) {
        throw "Uninstall left Explorie state behind. Inspect $root."
    }
    Remove-Item -LiteralPath $root -Recurse -Force
}
Write-Host "Windows $PreviousVersion to $CandidateVersion replacement, relaunch, settings, payload cleanup and uninstall passed."
