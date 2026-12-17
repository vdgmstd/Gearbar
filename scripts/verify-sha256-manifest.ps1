# Pre-publish gate: SHA256.txt must parse like the in-app updater and match Setup on disk.
# Usage:
#   .\scripts\verify-sha256-manifest.ps1 -ArtifactDir .\target\release
#   .\scripts\verify-sha256-manifest.ps1 -ManifestPath .\SHA256.txt -SetupPath .\GearBar-Setup.exe -PortablePath .\GearBar.exe
[CmdletBinding()]
param(
    [string]$ArtifactDir,
    [string]$ManifestPath,
    [string]$SetupPath,
    [string]$PortablePath
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

. (Join-Path $PSScriptRoot 'Sha256Manifest.ps1')

if ($ArtifactDir) {
    if (-not $ManifestPath) { $ManifestPath = Join-Path $ArtifactDir 'SHA256.txt' }
    if (-not $SetupPath) { $SetupPath = Join-Path $ArtifactDir $script:Sha256InstallerName }
    if (-not $PortablePath) {
        $candidate = Join-Path $ArtifactDir $script:Sha256PortableName
        if (Test-Path -LiteralPath $candidate) {
            $PortablePath = $candidate
        }
        else {
            $rustName = Join-Path $ArtifactDir 'gearbar.exe'
            if (Test-Path -LiteralPath $rustName) {
                $PortablePath = $rustName
            }
        }
    }
}

if (-not $ManifestPath -or -not $SetupPath) {
    throw 'Provide -ArtifactDir, or both -ManifestPath and -SetupPath.'
}

# Portable path on disk may be gearbar.exe while the manifest lists GearBar.exe.
$assertPortable = $null
if ($PortablePath) {
    $assertPortable = $PortablePath
    # Assert-Sha256Manifest matches by file name of PortablePath; stage rename when needed.
    if ([System.IO.Path]::GetFileName($PortablePath) -eq 'gearbar.exe') {
        $stagingDir = Join-Path ([System.IO.Path]::GetTempPath()) ('wb-sha256-verify-' + [Guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null
        $staged = Join-Path $stagingDir $script:Sha256PortableName
        Copy-Item -LiteralPath $PortablePath -Destination $staged -Force
        $assertPortable = $staged
    }
}

try {
    Assert-Sha256Manifest -ManifestPath $ManifestPath -SetupPath $SetupPath -PortablePath $assertPortable
}
finally {
    if ($assertPortable -and ($assertPortable -like '*wb-sha256-verify-*')) {
        Remove-Item -LiteralPath (Split-Path -Parent $assertPortable) -Recurse -Force -ErrorAction SilentlyContinue
    }
}
