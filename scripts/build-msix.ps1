[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$LegalArchive,
    [Parameter(Mandatory)][string]$Stage,
    [Parameter(Mandatory)][string]$Output,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Identity,
    [Parameter(Mandatory)][string]$Publisher,
    [Parameter(Mandatory)][string]$PublisherDisplayName
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'release-common.ps1')
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if ($Identity -notmatch '^[A-Za-z0-9.-]{3,50}$' -or $Publisher -notmatch '^[A-Za-z]+=.+' -or
    [string]::IsNullOrWhiteSpace($PublisherDisplayName)) { throw 'Invalid MSIX identity details.' }
$assets = Join-Path $Stage 'Assets'
$null = New-Item -ItemType Directory -Path $assets
foreach ($name in 'StoreLogo.png', 'Square44x44Logo.png', 'Square150x150Logo.png') {
    Copy-Item -LiteralPath (Join-Path $root "src-tauri/icons/$name") -Destination $assets
}
[xml]$manifest = Get-Content -Raw -Encoding utf8 -LiteralPath (Join-Path $root 'packaging/AppxManifest.xml')
$appExe = $manifest.Package.Applications.Application.Executable
if ($appExe -cne "$((Get-ReleaseIdentity $root).Binary).exe") { throw 'The MSIX executable name differs from the release configuration.' }
Copy-Item -LiteralPath $Executable -Destination (Join-Path $Stage $appExe)
Copy-Item -LiteralPath $LegalArchive -Destination (Join-Path $Stage 'Licenses.zip')
$manifest.Package.Identity.SetAttribute('Name', $Identity)
$manifest.Package.Identity.SetAttribute('Publisher', $Publisher)
$manifest.Package.Identity.SetAttribute('Version', "$Version.0")
$manifest.Package.Properties.PublisherDisplayName = $PublisherDisplayName
$manifest.Save((Join-Path $Stage 'AppxManifest.xml'))
Invoke-Native (Find-SdkTool makeappx.exe) pack /d $Stage /p $Output /o
