# Shared helpers for release SHA256.txt (sha256sum field order).
# Dot-source from write-sha256-manifest.ps1 / verify-sha256-manifest.ps1.
# Write always uses: <lowercase-hex>  <filename>
# Parse accepts both sha256sum and filename-first orders (matches src/updater.rs).

$script:Sha256InstallerName = 'GearBar-Setup.exe'
$script:Sha256PortableName = 'GearBar.exe'
$script:Sha256UpdaterError = 'A unique SHA-256 checksum for the installer is required.'

function Test-Sha256HexToken {
    param([Parameter(Mandatory)][string]$Token)
    return ($Token.Length -eq 64) -and ($Token -match '^[0-9A-Fa-f]{64}$')
}

function Get-FileSha256Lower {
    param([Parameter(Mandatory)][string]$Path)
    $hash = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
    return $hash.ToLowerInvariant()
}

function Get-Sha256ManifestEntries {
    <#
    .SYNOPSIS
      Parse SHA256.txt lines the same way the Rust updater does (both field orders).
    .OUTPUTS
      Objects with FileName and Hash (lowercase). Skips unparseable lines.
    #>
    param([Parameter(Mandatory)][string]$ManifestText)

    foreach ($line in ($ManifestText -split '\r?\n')) {
        $fields = @($line.Split([char[]]@(' ', "`t"), [System.StringSplitOptions]::RemoveEmptyEntries))
        if ($fields.Count -ne 2) { continue }

        $first = $fields[0]
        $second = $fields[1].TrimStart('*')
        $hash = $null
        $name = $null

        if ((Test-Sha256HexToken $first) -and -not (Test-Sha256HexToken $second)) {
            $hash = $first.ToLowerInvariant()
            $name = $second
        }
        elseif ((Test-Sha256HexToken $second) -and -not (Test-Sha256HexToken $first.TrimStart('*'))) {
            $hash = $second.ToLowerInvariant()
            $name = $first.TrimStart('*')
        }
        else {
            continue
        }

        [pscustomobject]@{
            FileName = $name
            Hash     = $hash
        }
    }
}

function Get-InstallerChecksumFromManifest {
    <#
    .SYNOPSIS
      Return the unique lowercase SHA-256 for GearBar-Setup.exe, or $null
      (same uniqueness rule as src/updater.rs checksum()).
    #>
    param([Parameter(Mandatory)][string]$ManifestText)

    $matches = @(
        Get-Sha256ManifestEntries -ManifestText $ManifestText |
            Where-Object { $_.FileName -eq $script:Sha256InstallerName }
    )
    if ($matches.Count -ne 1) { return $null }
    return $matches[0].Hash
}

function New-Sha256ManifestContent {
    <#
    .SYNOPSIS
      Build sha256sum-order SHA256.txt content for the given files.
      Each line: <lowercase-hex><two spaces><filename>
    #>
    param(
        [Parameter(Mandatory)]
        [System.IO.FileInfo[]]$Files
    )

    $lines = foreach ($file in $Files) {
        if (-not $file.Exists) {
            throw "Missing artifact: $($file.FullName)"
        }
        $hash = Get-FileSha256Lower -Path $file.FullName
        '{0}  {1}' -f $hash, $file.Name
    }
    return (($lines -join "`n") + "`n")
}

function Write-Sha256Manifest {
    <#
    .SYNOPSIS
      Hash release artifacts and write SHA256.txt in sha256sum order only.
    #>
    param(
        [Parameter(Mandatory)][string]$OutputPath,
        [Parameter(Mandatory)][string[]]$FilePaths
    )

    $files = foreach ($path in $FilePaths) {
        if (-not (Test-Path -LiteralPath $path)) {
            throw "Missing artifact: $path"
        }
        Get-Item -LiteralPath $path
    }

    $names = @($files | ForEach-Object { $_.Name })
    if ($names -notcontains $script:Sha256InstallerName) {
        throw "Refusing to write manifest without $($script:Sha256InstallerName) (in-app updater requires it)."
    }

    $content = New-Sha256ManifestContent -Files $files
    $dir = Split-Path -Parent $OutputPath
    if ($dir -and -not (Test-Path -LiteralPath $dir)) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
    }
    # UTF-8 without BOM; Unix newlines already in $content
    [System.IO.File]::WriteAllText($OutputPath, $content, [System.Text.UTF8Encoding]::new($false))
    return $OutputPath
}

function Assert-Sha256Manifest {
    <#
    .SYNOPSIS
      Fail if SHA256.txt cannot be parsed like the updater, or Setup hash mismatches disk.
    #>
    param(
        [Parameter(Mandatory)][string]$ManifestPath,
        [Parameter(Mandatory)][string]$SetupPath,
        [string]$PortablePath
    )

    if (-not (Test-Path -LiteralPath $ManifestPath)) {
        throw "Missing manifest: $ManifestPath"
    }
    if (-not (Test-Path -LiteralPath $SetupPath)) {
        throw "Missing setup: $SetupPath"
    }

    $text = [System.IO.File]::ReadAllText($ManifestPath)
    $expected = Get-InstallerChecksumFromManifest -ManifestText $text
    if (-not $expected) {
        throw @"
SHA256.txt has no unique parseable line for $($script:Sha256InstallerName).
In-app updates will fail with: "$($script:Sha256UpdaterError)"
Always generate the file with scripts/write-sha256-manifest.ps1 (sha256sum order: hash, two spaces, filename). Never paste Get-FileHash filename-first output.
Manifest: $ManifestPath
"@
    }

    $actual = Get-FileSha256Lower -Path $SetupPath
    if ($actual -ne $expected) {
        throw @"
SHA256.txt hash for $($script:Sha256InstallerName) does not match the file on disk.
  Manifest: $expected
  File:     $actual
  Path:     $SetupPath
In-app updates would fail checksum verification. Regenerate with scripts/write-sha256-manifest.ps1.
"@
    }

    if ($PortablePath) {
        if (-not (Test-Path -LiteralPath $PortablePath)) {
            throw "Missing portable EXE: $PortablePath"
        }
        $portableName = [System.IO.Path]::GetFileName($PortablePath)
        $portableEntries = @(
            Get-Sha256ManifestEntries -ManifestText $text |
                Where-Object { $_.FileName -eq $portableName }
        )
        if ($portableEntries.Count -eq 0) {
            throw "SHA256.txt is missing a line for $portableName (portable payload)."
        }
        if ($portableEntries.Count -gt 1) {
            throw "SHA256.txt has duplicate lines for $portableName."
        }
        $portableActual = Get-FileSha256Lower -Path $PortablePath
        if ($portableActual -ne $portableEntries[0].Hash) {
            throw @"
SHA256.txt hash for $portableName does not match the file on disk.
  Manifest: $($portableEntries[0].Hash)
  File:     $portableActual
  Path:     $PortablePath
"@
        }
    }

    Write-Host "OK: SHA256.txt parses like the updater; $($script:Sha256InstallerName) hash matches disk."
    Write-Host "  Setup: $expected"
}
