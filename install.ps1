#Requires -Version 5.1
<#
.SYNOPSIS
    Installs the Solarmax CM-B600L panel driver and leaves its icon in the tray.

.DESCRIPTION
    Checks the Rust toolchain, builds and copies both binaries, runs the diagnostic, renders a
    test frame, registers the logon task and starts the tray.

.PARAMETER Check
    Builds the binaries, runs the checks and stops. Registers no task and starts no tray.

.PARAMETER ProfilePath
    The layout to install. Defaults to Apex. (Named ProfilePath and not Profile
    because $Profile is an automatic PowerShell variable.)

.PARAMETER NoAutostart
    Builds the binaries but does not register the logon task.

.PARAMETER Yes
    Answers yes to the confirmation. For unattended runs.

.EXAMPLE
    .\install.ps1
    .\install.ps1 -Check
    .\install.ps1 -ProfilePath vmaxpanel\profiles\embers.json
#>
[CmdletBinding()]
param(
    [switch]$Check,
    [string]$ProfilePath = "vmaxpanel\profiles\apex.json",
    [switch]$NoAutostart,
    [switch]$Yes
)

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$paso = 0
function Paso([string]$texto) {
    $script:paso++
    Write-Host ""
    Write-Host "[$script:paso] $texto" -ForegroundColor Cyan
}
function Ok([string]$texto)    { Write-Host "    $texto" -ForegroundColor Green }
function Aviso([string]$texto) { Write-Host "    $texto" -ForegroundColor Yellow }
function Fatal([string]$texto) {
    Write-Host ""
    Write-Host "  $texto" -ForegroundColor Red
    Write-Host ""
    exit 1
}

Write-Host ""
Write-Host "  Solarmax CM-B600L panel driver" -ForegroundColor White
Write-Host "  ------------------------------"

# --- Windows -----------------------------------------------------------------

if (-not ($IsWindows -or $env:OS -eq "Windows_NT")) {
    Fatal "This panel is driven through Windows WMI and a Windows serial port. Windows only."
}

# --- Rust --------------------------------------------------------------------

Paso "Looking for the Rust toolchain (stable MSVC)"

$cargo = Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue |
         Select-Object -First 1
if (-not $cargo) {
    $cargoPath = Join-Path $HOME ".cargo\bin\cargo.exe"
    if (Test-Path $cargoPath) { $cargo = Get-Command $cargoPath -CommandType Application }
}
if (-not $cargo) {
    Write-Host ""
    Write-Host "  Cargo is not installed." -ForegroundColor Red
    Write-Host "  Install the stable MSVC Rust toolchain, then reopen this console:"
    Write-Host "      winget install Rustlang.Rustup" -ForegroundColor White
    Write-Host ""
    exit 1
}
Ok "Cargo ($($cargo.Source))"

# --- build -------------------------------------------------------------------

Paso "Building the release binaries"

if (-not (Test-Path "rust\Cargo.toml")) {
    Fatal "rust\Cargo.toml is not here. Run this script from the folder it came in."
}

& $cargo.Source build --release --manifest-path rust/Cargo.toml
if ($LASTEXITCODE -ne 0) {
    Fatal "Cargo could not build the application. Check the errors above and the stable MSVC toolchain."
}
Copy-Item -LiteralPath "rust\target\release\vmaxpanel.exe" -Destination ".\vmaxpanel.exe" -Force
Copy-Item -LiteralPath "rust\target\release\vmaxpanelw.exe" -Destination ".\vmaxpanelw.exe" -Force
Ok "vmaxpanel.exe and vmaxpanelw.exe are next to vmaxpanel\profiles"

# --- diagnostic --------------------------------------------------------------

Paso "Checking the hardware and the sensors"

if (-not (Test-Path $ProfilePath)) {
    Fatal "The layout $ProfilePath does not exist."
}

# The layout being installed, not the default one: without --profile the
# diagnostic reports on a different file from the one about to be registered.
.\vmaxpanel.exe --profile $ProfilePath --diagnose
$diagnostico = $LASTEXITCODE

Write-Host ""
if ($diagnostico -ne 0) {
    Aviso "Something marked MISSING above blocks installation. Fix it and run this again."
    Aviso "Anything marked optional is safe to ignore: the panel runs without it."
    if (-not $Check) { exit 1 }
} else {
    Ok "Everything needed is present"
}

# --- test frame --------------------------------------------------------------

Paso "Rendering a test frame"

$png = Join-Path $env:TEMP "vmaxpanel-install-preview.png"
.\vmaxpanel.exe --profile $ProfilePath --save $png
if ($LASTEXITCODE -ne 0) { Fatal "The layout could not be rendered (see the output above)." }
Ok "Written to $png"
Ok "Open it to see exactly what the panel will show."

if ($Check) {
    Write-Host ""
    Write-Host "  Build and checks done. No task was registered and no tray was started (-Check)." -ForegroundColor White
    Write-Host ""
    exit 0
}

# --- autostart ---------------------------------------------------------------

if ($NoAutostart) {
    Write-Host ""
    Write-Host "  Binaries built. The logon task was not registered (-NoAutostart)." -ForegroundColor White
    Write-Host ""
    exit 0
}

Paso "Registering it to start with Windows"

$esAdmin = ([Security.Principal.WindowsPrincipal] `
            [Security.Principal.WindowsIdentity]::GetCurrent() `
           ).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)

if (-not $esAdmin) {
    Write-Host ""
    Write-Host "  This step needs an administrator console." -ForegroundColor Yellow
    Write-Host "  The panel reads temperatures and disk health, and those need elevation."
    Write-Host ""
    Write-Host "  Right-click PowerShell, choose 'Run as administrator', then:"
    Write-Host "      cd `"$PSScriptRoot`"" -ForegroundColor White
    Write-Host "      .\install.ps1" -ForegroundColor White
    Write-Host ""
    exit 1
}

if (-not $Yes) {
    Write-Host ""
    Write-Host "  This registers a scheduled task named PanelVitals that starts the panel"
    Write-Host "  every time you log in, with administrator rights."
    Write-Host ""
    $r = Read-Host "  Register it? [Y/n]"
    if ($r -and $r -notmatch '^(y|yes|s|si)$') {
        Write-Host ""
        Write-Host "  Nothing was registered. Start it by hand whenever you want:" -ForegroundColor White
        Write-Host "      .\install.ps1 -NoAutostart" -ForegroundColor White
        Write-Host ""
        exit 0
    }
}

.\vmaxpanel.exe --profile $ProfilePath --install
if ($LASTEXITCODE -ne 0) { Fatal "The task could not be registered (see the output above)." }
Ok "Task PanelVitals registered"

# --- start it ----------------------------------------------------------------

Paso "Starting it"

Start-ScheduledTask -TaskName "PanelVitals"
Start-Sleep -Seconds 4

.\vmaxpanel.exe --status
$estado = $LASTEXITCODE

Write-Host ""
if ($estado -eq 0) {
    Write-Host "  Done. The panel is drawing." -ForegroundColor Green
} else {
    Write-Host "  Installed, but it is not drawing yet." -ForegroundColor Yellow
    Write-Host "  If the panel is unplugged or LCD Control is holding the port, it keeps retrying."
}

Write-Host ""
Write-Host "  The icon is in your tray, next to the clock." -ForegroundColor White
Write-Host "  Right-click it for the menu: pause, change the layout, open the editor."
Write-Host "  Windows hides new tray icons by default - click the arrow to see it,"
Write-Host "  and drag it out to keep it visible."
Write-Host ""
