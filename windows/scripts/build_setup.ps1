param(
    [string]$Version = "0.1.0",
    [string]$Target = "x86_64-pc-windows-msvc",
    [string]$OutputDir = "",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$WindowsDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$CleanVersion = $Version.TrimStart("v")

if (-not $SkipBuild) {
    Push-Location $WindowsDir
    try {
        cargo build --release --target $Target
        if ($LASTEXITCODE -ne 0) {
            exit $LASTEXITCODE
        }
    } finally {
        Pop-Location
    }
}

$ExePath = Join-Path $WindowsDir "target\$Target\release\PCRelayWindows.exe"
if (-not (Test-Path $ExePath)) {
    throw "Executable not found: $ExePath"
}

$Iscc = $null
$Cmd = Get-Command iscc -ErrorAction SilentlyContinue
if ($Cmd) {
    $Iscc = $Cmd.Source
} else {
    $Candidates = @(
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    )
    foreach ($Path in $Candidates) {
        if (Test-Path $Path) {
            $Iscc = $Path
            break
        }
    }
}

if (-not $Iscc) {
    throw "Inno Setup 6 (ISCC.exe) not found. Install it via: winget install JRSoftware.InnoSetup"
}

if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $WindowsDir "target\installer"
}
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

$IssPath = Join-Path $WindowsDir "installer\PCRelayWindows.iss"
& $Iscc "/DMyAppVersion=$CleanVersion" "/DMyExePath=$ExePath" "/DMyOutputDir=$OutputDir" $IssPath
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

Write-Host "Built installer: $(Join-Path $OutputDir 'PCRelayWindows-win-x64-setup.exe')"
