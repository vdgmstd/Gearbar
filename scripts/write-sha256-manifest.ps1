# Generate SHA256.txt in sha256sum order for release artifacts.
# Usage (from repo root, after building Setup + portable EXE):
#   .\scripts\write-sha256-manifest.ps1 -ArtifactDir .\target\release
#   .\scripts\write-sha256-manifest.ps1 -SetupPath .\GearBar-Setup.exe -PortablePath .\GearBar.exe -OutFile .\SHA256.txt
#
# Never paste Get-FileHash output by hand — that produced filename-first lines and broke updates.
[CmdletBinding()]
param(
    [string]$ArtifactDir,
    [string]$SetupPath,
    [string]$PortablePath,
    [string]$OutFile
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

. (Join-Path $PSScriptRoot 'Sha256Manifest.ps1')

if ($ArtifactDir) {
    if (-not $SetupPath) {
        $SetupPath = Join-Path $ArtifactDir $script:Sha256InstallerName
    }
    if (-not $PortablePath) {
        $candidate = Join-Path $ArtifactDir $script:Sha256PortableName
        if (Test-Path -LiteralPath $candidate) {
            $PortablePath = $candidate
        }
        else {
            # cargo output name before portable packaging renames it.
            $rustName = Join-Path $ArtifactDir 'gearbar.exe'
            if (Test-Path -LiteralPath $rustName) {
                $PortablePath = $rustName
            }
        }
    }
    if (-not $OutFile) {
        $OutFile = Join-Path $ArtifactDir 'SHA256.txt'
    }
}

if (-not $SetupPath) {
    throw 'Provide -ArtifactDir or -SetupPath.'
}
if (-not (Test-Path -LiteralPath $SetupPath)) {
    throw "Missing setup: $SetupPath"
}
if (-not $OutFile) {
    $OutFile = Join-Path (Split-Path -Parent (Resolve-Path -LiteralPath $SetupPath)) 'SHA256.txt'
}

# Entries: release asset name => path on disk
$entries = [ordered]@{
    ($script:Sha256InstallerName) = (Resolve-Path -LiteralPath $SetupPath).Path
}
if ($PortablePath) {
    if (-not (Test-Path -LiteralPath $PortablePath)) {
        throw "Missing portable EXE: $PortablePath"
    }
    $entries[$script:Sha256PortableName] = (Resolve-Path -LiteralPath $PortablePath).Path
}

$lines = foreach ($name in $entries.Keys) {
    $hash = Get-FileSha256Lower -Path $entries[$name]
    '{0}  {1}' -f $hash, $name
}
$content = (($lines -join "`n") + "`n")

$dir = Split-Path -Parent $OutFile
if ($dir -and -not (Test-Path -LiteralPath $dir)) {
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
}
[System.IO.File]::WriteAllText($OutFile, $content, [System.Text.UTF8Encoding]::new($false))

Write-Host "Wrote $OutFile"
Get-Content -LiteralPath $OutFile | ForEach-Object { Write-Host "  $_" }
