#Requires -Version 7.0
[CmdletBinding()]
param(
    [ValidateSet('Unsigned','OV')][string]$Mode = 'Unsigned',
    [switch]$StoreMsix,
    [switch]$TestMsix,
    [switch]$FromWorkingTree,
    [switch]$PrivacyPreview,
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. (Join-Path $PSScriptRoot 'release-common.ps1')
if ($StoreMsix -and ($TestMsix -or $Mode -ne 'Unsigned')) {
    throw 'Store submission is a separate unsigned MSIX build. Choose it without OV or local test signing.'
}
if ($FromWorkingTree -and -not $StoreMsix) { throw 'FromWorkingTree is for unsigned Store submission artifacts.' }
if ($PrivacyPreview -and -not $StoreMsix) { throw 'PrivacyPreview is for an unsigned Store candidate only.' }
$distribution = if ($StoreMsix) { 'StoreSubmission' } else { $Mode }
if ($TestMsix -and $Mode -ne 'Unsigned') { throw 'The local test MSIX belongs in an unsigned test build.' }
Push-Location $root
$previousLicenseArchive = $env:SVR_LICENSE_ARCHIVE
$previousCargoTarget = $env:CARGO_TARGET_DIR
$lock = $null
try {
    $lockRoot = Join-Path $root '.release-stage'
    $null = New-Item -ItemType Directory -Force -Path $lockRoot
    $lock = [IO.File]::Open((Join-Path $lockRoot 'build.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    $info = Get-ReleaseIdentity $root
    $commit = [string](Invoke-Native git rev-parse HEAD)
    $dirty = @(Invoke-Native git status --porcelain=v1 --untracked-files=normal).Count -gt 0
    if ($dirty -and ($Mode -eq 'OV' -or ($StoreMsix -and -not $FromWorkingTree))) {
        throw 'Use a clean checkout or explicitly record the Store working-tree build with -FromWorkingTree.'
    }
    if ($Mode -eq 'OV' -and ($env:SVR_SIGNING_THUMBPRINT -notmatch '^[\da-fA-F]{40}$' -or -not $env:SVR_TIMESTAMP_URL)) {
        throw 'An OV certificate and RFC 3161 timestamp URL are required.'
    }
    $storeProduct = if ($StoreMsix) { Get-StoreProduct $root $info.Version }
    $publication = Get-PrivacyPublication
    if (!$publication.configured -and ($Mode -eq 'OV' -or ($StoreMsix -and !$PrivacyPreview))) {
        throw 'Set SVR_PRIVACY_CONTACT and SVR_PRIVACY_POLICY_URL for formal distribution. A Store verification candidate can use -PrivacyPreview.'
    }
    if ($PrivacyPreview -and $publication.configured) { throw 'Privacy details are configured. Omit -PrivacyPreview for the submission build.' }

    $runId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N').Substring(0, 8)
    $stage = Join-Path $root ".release-stage/$runId"
    $artifacts = Join-Path $stage 'artifacts'
    $null = New-Item -ItemType Directory -Path $artifacts
    if (-not $OutputDirectory) {
        $parent = if ($Mode -eq 'OV' -or $StoreMsix) { 'dist' } else { 'dist-unsigned' }
        $OutputDirectory = Join-Path $root "$parent/$runId"
    }
    $output = [IO.Path]::GetFullPath($OutputDirectory)
    if (Test-Path -LiteralPath $output) { throw "Output path already exists: $output" }

    $sourcePaths = @(Invoke-Native -Program git -Arguments @('-c','core.quotepath=false','ls-files','--cached','--others','--exclude-standard') |
        Where-Object { $_ -match '^(src/|src-tauri/(src/|icons/|capabilities/|[^/]+$)|scripts/|tests/|packaging/|THIRD_PARTY_LICENSES/|docs/[^/]+$|[^/]+$)' -and
            (Test-Path -LiteralPath $_ -PathType Leaf) } | Sort-Object -Unique)
    $snapshot = @(foreach ($path in $sourcePaths) {
        [pscustomobject]@{ name = $path; sha256 = Get-Sha $path }
    })
    & (Join-Path $PSScriptRoot 'build-licenses.ps1') -Stage $stage
    $licenseArchive = Join-Path $stage 'Licenses.zip'
    $privacyStatus = if ($publication.configured) { 'Configured' } else { 'Unconfigured' }
    $env:SVR_LICENSE_ARCHIVE = $null
    $label = if ($Mode -eq 'OV') { '' } else { '-unsigned' }
    $base = $info.Artifact
    $version = $info.Version
    $setupName = "$base-Setup-$version-x64$label.exe"
    $portableName = "$base-Portable-$version-x64$label.exe"
    $zipName = "$base-Portable-$version-x64$label.zip"
    $legalName = "$base-Licenses-$version.zip"

    $cargoTarget = Join-Path $root 'src-tauri/target'
    if ($previousCargoTarget) {
        $cargoTarget = [IO.Path]::GetFullPath($previousCargoTarget, $root)
        $env:CARGO_TARGET_DIR = $cargoTarget
    }
    $releaseBin = Join-Path $cargoTarget 'release'
    $compiled = Join-Path $releaseBin "$($info.Binary).exe"
    $regularExe = Join-Path $stage "$($info.Binary).exe"
    if ($StoreMsix) {
        Invoke-Native -Program cargo -Arguments @('build','--manifest-path','src-tauri/Cargo.toml','--locked','--release','--features','store-data')
        Copy-Item -LiteralPath $compiled -Destination $regularExe
    } else {
        $config = @{ bundle = @{ licenseFile = '../EULA.txt'; resources = @{ $licenseArchive = 'Licenses.zip' } } }
        if ($Mode -eq 'OV') {
            $config.bundle.windows = @{ signCommand = @{
                cmd = 'pwsh.exe'
                args = @('-NoProfile','-NonInteractive','-File',(Join-Path $PSScriptRoot 'sign-windows.ps1'),'-Path','%1')
            } }
        }
        $configFile = Join-Path $stage 'release-config.json'
        Write-Json $configFile $config
        $buildArgs = @('run','tauri','--','build','--ci','--bundles','nsis','--config',$configFile,'--no-binary-patching')
        if ($Mode -eq 'Unsigned') { $buildArgs += '--no-sign' }
        $buildArgs += @('--','--locked')
        Invoke-Native -Program npm.cmd -Arguments $buildArgs
        $installer = Join-Path $releaseBin "bundle/nsis/$($info.Product)_${version}_x64-setup.exe"
        Copy-Item -LiteralPath $installer -Destination (Join-Path $artifacts $setupName)
        Copy-Item -LiteralPath $compiled -Destination $regularExe
        $env:SVR_LICENSE_ARCHIVE = $licenseArchive
        Invoke-Native -Program cargo -Arguments @('build','--manifest-path','src-tauri/Cargo.toml','--locked','--release','--features','portable')
        $portable = Join-Path $artifacts $portableName
        Copy-Item -LiteralPath (Join-Path $releaseBin "$($info.Binary).exe") -Destination $portable
        if ($Mode -eq 'OV') {
            & (Join-Path $PSScriptRoot 'sign-windows.ps1') -Path $portable
            Assert-CodeSignature (Join-Path $artifacts $setupName) $env:SVR_SIGNING_THUMBPRINT
            Assert-CodeSignature $regularExe $env:SVR_SIGNING_THUMBPRINT
        }

        $portableStage = Join-Path $stage 'portable'
        $null = New-Item -ItemType Directory -Path $portableStage
        Copy-Item -LiteralPath $portable,(Join-Path $root 'EULA.txt'),(Join-Path $root 'THIRD_PARTY_NOTICES.md') -Destination $portableStage
        $readme = (Get-Content -Raw -Encoding utf8 -LiteralPath 'packaging/README-Portable.txt').
            Replace('{{VERSION}}', $version).Replace('{{PORTABLE_EXE}}', $portableName).
            Replace('{{PORTABLE_DATA}}', 'Simple-Voice-Recorder-PortableData')
        [IO.File]::WriteAllText((Join-Path $portableStage 'README.txt'), $readme)
        Compress-Archive -Path (Join-Path $portableStage '*') -DestinationPath (Join-Path $artifacts $zipName) -CompressionLevel Optimal
    }
    Copy-Item -LiteralPath $licenseArchive -Destination (Join-Path $artifacts $legalName)

    $msix = $null
    if ($StoreMsix -or $TestMsix) {
        $msixExe = $regularExe
        if ($TestMsix) {
            $env:SVR_LICENSE_ARCHIVE = $null
            Invoke-Native -Program cargo -Arguments @('build','--manifest-path','src-tauri/Cargo.toml','--locked','--release','--features','store-data')
            $msixExe = Join-Path $stage 'msix-app.exe'
            Copy-Item -LiteralPath $compiled -Destination $msixExe
        }
        $identity = if ($StoreMsix) { $storeProduct.identity } else { 'SimpleVoiceRecorder.LocalTest' }
        $publisher = if ($StoreMsix) { $storeProduct.publisher } else { 'CN=Simple Voice Recorder Local Test' }
        $display = if ($StoreMsix) { $storeProduct.publisherDisplayName } else { 'Local Test' }
        $kind = if ($StoreMsix) { 'StoreSubmission' } else { 'LocalTest' }
        $variant = if ($PrivacyPreview) { 'StoreSubmission-PrivacyPreview' } else { $kind }
        $msix = @{
            file = "$base-$variant-$version-x64-unsigned.msix"; identity = $identity
            publisher = $publisher; publisherDisplayName = $display; purpose = $kind
            executableHash = Get-Sha $msixExe; dataProtection = 'WindowsUserDPAPI'
        }
        & (Join-Path $PSScriptRoot 'build-msix.ps1') -Executable $msixExe -LegalArchive $licenseArchive `
            -Stage (Join-Path $stage 'msix') -Output (Join-Path $artifacts $msix.file) -Version $version `
            -Identity $identity -Publisher $publisher -PublisherDisplayName $display
        $msix.packageFamilyName = Get-MsixFamilyName (Join-Path $artifacts $msix.file)
        if ($StoreMsix) {
            $msix.storeId = $storeProduct.storeId
            if ($msix.packageFamilyName -cne $storeProduct.packageFamilyName) { throw 'MSIX Package Family Name differs from Partner Center.' }
        }
    }

    foreach ($file in $snapshot) {
        if ($file.sha256 -ne (Get-Sha $file.name)) { throw "Source changed during packaging: $($file.name)" }
    }
    if ((Invoke-Native git rev-parse HEAD) -cne $commit) { throw 'Build commit changed during packaging.' }
    $files = @(foreach ($file in Get-ChildItem -LiteralPath $artifacts -File) {
        $hash = Get-Sha $file.FullName
        [IO.File]::WriteAllText("$($file.FullName).sha256", "$hash  $($file.Name)`n")
        [pscustomobject]@{ name = $file.Name; bytes = $file.Length; sha256 = $hash }
    })
    Write-Json (Join-Path $artifacts 'release-build.json') @{
        schema = 4; version = $version; commit = $commit; dirty = $dirty; mode = $distribution; msix = $msix
        storeWorkingTree = [bool]($StoreMsix -and $dirty -and $FromWorkingTree)
        installedExecutableHash = Get-Sha $regularExe
        timestamp = [DateTime]::UtcNow.ToString('o'); files = $files; source = $snapshot
        privacy = @{ status = $privacyStatus; policyUrl = $publication.policyUrl
            sha256 = Get-Sha (Join-Path $stage 'licenses/PRIVACY.md') }
    }
    & (Join-Path $PSScriptRoot 'verify-release.ps1') -Directory $artifacts -RequireOV:($Mode -eq 'OV') -RequireStoreSubmission:($StoreMsix -and !$PrivacyPreview)
    $null = New-Item -ItemType Directory -Force -Path (Split-Path $output)
    Move-Item -LiteralPath $artifacts -Destination $output
    Write-Output "Distribution: $output"
}
finally {
    $env:SVR_LICENSE_ARCHIVE = $previousLicenseArchive
    $env:CARGO_TARGET_DIR = $previousCargoTarget
    if ($lock) { $lock.Dispose() }
    Pop-Location
    if ($stage -and (Test-Path -LiteralPath $stage)) {
        $resolved = (Resolve-Path -LiteralPath $stage).Path
        $prefix = (Join-Path $root '.release-stage') + [IO.Path]::DirectorySeparatorChar
        if ($resolved.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
}
