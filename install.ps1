<#
.SYNOPSIS
    Install Nyx for the current user.

.DESCRIPTION
    Copies Nyx.exe to %LOCALAPPDATA%\Programs\Nyx, puts a shortcut in the Start menu, optionally
    adds "Open Nyx here" to Explorer's context menu, and optionally puts the folder on PATH.

    Per user, and deliberately. Nothing here needs administrator rights: %LOCALAPPDATA% and HKCU
    are both writable by the person running this, which means no UAC prompt, no shared state, and
    an uninstall that cannot leave something behind for another account.

    Nyx keeps its settings in %APPDATA%\Nyx and its generated shell scripts in %LOCALAPPDATA%\Nyx.
    Neither is touched here, so reinstalling over an existing copy keeps your config.

.PARAMETER Source
    The Nyx.exe to install. Defaults to target\release\Nyx.exe beside this script.

.PARAMETER NoContextMenu
    Skip the Explorer "Open Nyx here" entry.

.PARAMETER AddToPath
    Add the install folder to the user's PATH without prompting, so `nyx` works from any shell.

.PARAMETER NoPathPrompt
    Skip the interactive "Want to add Nyx to PATH?" prompt.

.EXAMPLE
    cargo build --release
    .\install.ps1
#>
[CmdletBinding()]
param(
    [string] $Source,
    [switch] $NoContextMenu,
    [switch] $AddToPath,
    [switch] $NoPathPrompt
)

$ErrorActionPreference = 'Stop'

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
if (-not $Source) { $Source = Join-Path $here 'target\release\Nyx.exe' }

if (-not (Test-Path $Source)) {
    Write-Error "No executable at $Source. Run ``cargo build --release`` first, or pass -Source."
}

$installDir = Join-Path $env:LOCALAPPDATA 'Programs\Nyx'
$target     = Join-Path $installDir 'Nyx.exe'

Write-Host "Installing Nyx"
Write-Host "  from $Source"
Write-Host "  to   $installDir"

if (-not (Test-Path $installDir)) {
    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
}

Start-Process -FilePath $Source -ArgumentList '--stop-launcher' -Wait -WindowStyle Hidden
Start-Sleep -Milliseconds 200

# A running Nyx holds its own executable open, and the copy fails with a message about the file
# being in use rather than about what to do. Say what to do.
$running = Get-Process -Name 'nyx' -ErrorAction SilentlyContinue |
           Where-Object { $_.Path -eq $target }
if ($running) {
    Write-Error "Nyx is running from $target. Close it and run this again."
}

Copy-Item -Path $Source -Destination $target -Force
Write-Host "  copied Nyx.exe"
foreach ($asset in @('icons', 'cursors', 'sounds')) {
    $assetSource = Join-Path (Split-Path -Parent $Source) $asset
    if (Test-Path -LiteralPath $assetSource) {
        Copy-Item -LiteralPath $assetSource -Destination $installDir -Recurse -Force
    }
}

Start-Process -FilePath $target -ArgumentList '--refresh-launcher' -Wait -WindowStyle Hidden

# --- Start menu ------------------------------------------------------------------------------
$startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$shortcut  = Join-Path $startMenu 'Nyx.lnk'
$shell     = New-Object -ComObject WScript.Shell
$link      = $shell.CreateShortcut($shortcut)
$link.TargetPath       = $target
$link.WorkingDirectory = $env:USERPROFILE
$link.Description      = 'Nyx terminal'
$link.Save()
Write-Host "  Start menu shortcut"

# --- Explorer context menu -------------------------------------------------------------------
# Done by Nyx.exe itself rather than by writing the keys here. Two implementations of the same
# registry layout means one of them is quietly wrong, and the one that matters is the one the
# settings window uses.
#
# `Start-Process -Wait`, not `& $target`: Nyx.exe is a GUI-subsystem binary, so a shell does not
# wait for it and $LASTEXITCODE is never set. Calling it the obvious way reports success no matter
# what happened.
if (-not $NoContextMenu) {
    $proc = Start-Process -FilePath $target -ArgumentList '--install-context-menu' -Wait -PassThru -NoNewWindow
    if ($proc.ExitCode -eq 0) {
        Write-Host '  "Open Nyx here" added to Explorer (under "Show more options" on Windows 11)'
    } else {
        Write-Warning "  could not add the Explorer context menu (exit $($proc.ExitCode))"
    }
} else {
    # Respect -NoContextMenu on first launch instead of re-registering automatically.
    $markerDir = Join-Path $env:LOCALAPPDATA 'Nyx'
    New-Item -ItemType Directory -Force -Path $markerDir | Out-Null
    Set-Content -Path (Join-Path $markerDir 'context-menu-initialized') -Value '1' -Encoding ascii
}

# --- PATH ------------------------------------------------------------------------------------
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$normalizedInstallDir = $installDir.Trim().TrimEnd('\', '/')
$alreadyOnPath = $false
if ($userPath) {
    $alreadyOnPath = @($userPath -split ';' | Where-Object {
        $_.Trim().Trim('"').TrimEnd('\', '/') -ieq $normalizedInstallDir
    }).Count -gt 0
}

$shouldAddToPath = $false
if ($alreadyOnPath) {
    Write-Host "  already on PATH"
} elseif ($AddToPath) {
    $shouldAddToPath = $true
} elseif (-not $NoPathPrompt) {
    $interactive = [Environment]::UserInteractive -and -not [Console]::IsInputRedirected
    if ($interactive) {
        Write-Host ""
        $reply = Read-Host "Want to add Nyx to PATH? [Y/n]"
        if ([string]::IsNullOrWhiteSpace($reply) -or $reply -match '^(?i)y(es)?$') {
            $shouldAddToPath = $true
        } else {
            # Remember the choice so Nyx does not ask the same question again on first launch.
            $markerDir = Join-Path $env:LOCALAPPDATA 'Nyx'
            New-Item -ItemType Directory -Force -Path $markerDir | Out-Null
            Set-Content -Path (Join-Path $markerDir 'path-prompt-dismissed') -Value '1' -Encoding ascii
        }
    }
}

if ($shouldAddToPath) {
    $trimmed = if ($userPath) { $userPath.TrimEnd(';') } else { '' }
    $new = if ([string]::IsNullOrEmpty($trimmed)) { $installDir } else { "$trimmed;$installDir" }
    [Environment]::SetEnvironmentVariable('Path', $new, 'User')
    Write-Host "  added to PATH (open a new shell to pick it up)"
}

Write-Host ""
Write-Host "Done. Launch it from the Start menu, or:"
Write-Host "    $target"
Write-Host ""
Write-Host "Settings live in $env:APPDATA\Nyx\config.toml, or press Ctrl+, in the terminal."
Write-Host "To remove it again: .\uninstall.ps1"
