#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$Directory,
    [switch]$RequireOV,
    [switch]$RequireStoreSubmission,
    [string]$StoreSignedMsix
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. (Join-Path $PSScriptRoot 'release-common.ps1')
$info = Get-ReleaseIdentity $root
if (-not $Directory) {
    $parent = if ($RequireOV -or $RequireStoreSubmission -or $StoreSignedMsix) { 'dist' } else { 'dist-unsigned' }
    $Directory = (Get-ChildItem -LiteralPath (Join-Path $root $parent) -Directory |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
}
$Directory = (Resolve-Path -LiteralPath $Directory).Path
$metadata = Get-Content -Raw -LiteralPath (Join-Path $Directory 'release-build.json') | ConvertFrom-Json
if ($metadata.version -cne $info.Version -or $metadata.commit -notmatch '^[a-f0-9]{40}$' -or
    $metadata.installedExecutableHash -notmatch '^[a-f0-9]{64}$' -or $metadata.mode -cnotin @('OV','Unsigned','StoreSubmission') -or $metadata.dirty -isnot [bool] -or
    ($RequireOV -and $metadata.mode -ne 'OV') -or
    (($RequireStoreSubmission -or $StoreSignedMsix) -and ($metadata.mode -ne 'StoreSubmission' -or $metadata.schema -ne 4)) -or
    ($metadata.mode -eq 'OV' -and $metadata.dirty) -or
    ($metadata.mode -eq 'StoreSubmission' -and $metadata.dirty -and ($metadata.schema -ne 4 -or $metadata.storeWorkingTree -isnot [bool] -or -not $metadata.storeWorkingTree)) -or
    ($metadata.schema -and $metadata.schema -notin @(2,3,4))) {
    throw 'Invalid build manifest or distribution signature mode.'
}
if (($RequireStoreSubmission -or $StoreSignedMsix -or $RequireOV) -and $metadata.privacy.status -cne 'Configured') {
    throw 'Formal distribution requires configured privacy contact and policy URL.'
}
if ($metadata.privacy -and ($metadata.privacy.status -cnotin @('Configured','Unconfigured') -or
    $metadata.privacy.sha256 -cnotmatch '^[a-f0-9]{64}$' -or
    ($metadata.privacy.status -ceq 'Configured' -and !(Test-PublicHttps $metadata.privacy.policyUrl)) -or
    ($metadata.privacy.status -ceq 'Unconfigured' -and $metadata.privacy.policyUrl))) {
    throw 'Invalid privacy policy metadata.'
}

function Assert-Set([string[]]$Expected, [string[]]$Actual, [string]$Label) {
    if ($Expected.Count -ne $Actual.Count -or ($Expected | Where-Object { $_ -cnotin $Actual }) -or
        ($Actual | Group-Object | Where-Object Count -GT 1)) {
        throw "$Label mismatch. Expected [$($Expected -join ', ')], got [$($Actual -join ', ')]."
    }
}

function Read-Entry($Archive, [string]$Name) {
    $entry = $Archive.GetEntry($Name)
    if (-not $entry) { throw "Archive entry is missing: $Name" }
    $reader = [IO.StreamReader]::new($entry.Open(), [Text.UTF8Encoding]::new($false, $true))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}

function Get-EntryHash($Archive, [string]$Name) {
    $entry = $Archive.GetEntry($Name)
    if (-not $entry -or $entry.Length -le 0) { throw "Archive entry is missing or empty: $Name" }
    $stream = $entry.Open()
    try { return (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash.ToLowerInvariant() }
    finally { $stream.Dispose() }
}

function Test-Executable([IO.FileInfo]$File) {
    $v = $File.VersionInfo
    $fixedFile = "$($v.FileMajorPart).$($v.FileMinorPart).$($v.FileBuildPart).$($v.FilePrivatePart)"
    $fixedProduct = "$($v.ProductMajorPart).$($v.ProductMinorPart).$($v.ProductBuildPart).$($v.ProductPrivatePart)"
    if ($v.FileVersion -cnotin @($info.Version, "$($info.Version).0") -or
        $v.ProductVersion -cnotin @($info.Version, "$($info.Version).0") -or
        $fixedFile -cne "$($info.Version).0" -or $fixedProduct -cne "$($info.Version).0" -or
        $v.ProductName -cne $info.Product -or $v.CompanyName -cne $info.Publisher) {
        throw "Missing or inconsistent version, product or publisher metadata: $($File.Name)"
    }
    if ($metadata.mode -eq 'OV') {
        if ($env:SVR_SIGNING_THUMBPRINT -notmatch '^[\da-fA-F]{40}$') {
            throw 'SVR_SIGNING_THUMBPRINT is required to verify the OV signer.'
        }
        Assert-CodeSignature $File.FullName $env:SVR_SIGNING_THUMBPRINT
    } elseif ((Get-AuthenticodeSignature -LiteralPath $File.FullName).Status -ne 'NotSigned') {
        throw "Unexpected signature in unsigned distribution: $($File.Name)"
    }
    if ($metadata.schema -eq 4) {
        Invoke-Native -Program node -Arguments @('-e',
            'const b=require("node:fs").readFileSync(process.argv[1]); if (["lame.min.js","mp3-worker.js","lamejs-1.2.1.tgz","Application-Source.zip"].some(s=>b.includes(s))) process.exit(1)', $File.FullName)
    }
}

$label = if ($metadata.mode -eq 'OV') { '' } else { '-unsigned' }
$stem = $info.Artifact
$version = $info.Version
$appExe = "$($info.Binary).exe"
$setup = "$stem-Setup-$version-x64$label.exe"
$portable = "$stem-Portable-$version-x64$label.exe"
$zip = "$stem-Portable-$version-x64$label.zip"
$legal = "$stem-Licenses-$version.zip"
$storeSubmission = $metadata.mode -eq 'StoreSubmission'
$names = @(if ($storeSubmission) { $legal } else { $setup; $portable; $zip; $legal })
if ($storeSubmission -and $metadata.msix.purpose -ne 'StoreSubmission') {
    throw 'The Store profile must contain an unsigned Store submission MSIX.'
}
if ($metadata.msix) {
    $msix = $metadata.msix
    $variant = if ($storeSubmission -and $metadata.privacy.status -ceq 'Unconfigured') {
        'StoreSubmission-PrivacyPreview'
    } else { $msix.purpose }
    if ($msix.purpose -cnotin @('LocalTest','StoreSubmission') -or
        $msix.file -cne "$stem-$variant-$version-x64-unsigned.msix" -or
        ($msix.purpose -eq 'StoreSubmission' -and -not $storeSubmission) -or
        ($metadata.schema -in @(3,4) -and ($msix.dataProtection -cne 'WindowsUserDPAPI' -or
            ($msix.purpose -eq 'LocalTest' -and $msix.executableHash -ceq $metadata.installedExecutableHash))) -or
        ($msix.purpose -eq 'StoreSubmission' -and ($msix.identity -eq 'SimpleVoiceRecorder.LocalTest' -or
            $msix.publisher -eq 'CN=Simple Voice Recorder Local Test')) -or
        ($msix.purpose -eq 'LocalTest' -and ($metadata.mode -ne 'Unsigned' -or $msix.identity -cne 'SimpleVoiceRecorder.LocalTest' -or
            $msix.publisher -cne 'CN=Simple Voice Recorder Local Test' -or $msix.publisherDisplayName -cne 'Local Test'))) {
        throw 'Invalid MSIX purpose or filename.'
    }
    if ($storeSubmission) {
        $storeProduct = Get-StoreProduct $root $version
        if ($msix.identity -cne $storeProduct.identity -or $msix.publisher -cne $storeProduct.publisher -or
            $msix.publisherDisplayName -cne $storeProduct.publisherDisplayName -or
            $msix.packageFamilyName -cne $storeProduct.packageFamilyName -or $msix.storeId -cne $storeProduct.storeId) {
            throw 'MSIX data does not match the Partner Center product identity.'
        }
    }
    $names += $msix.file
}
Assert-Set $names @($metadata.files | ForEach-Object name) 'Build manifest artifacts'
Assert-Set (@('release-build.json') + $names + @($names | ForEach-Object { "$_.sha256" })) `
    @(Get-ChildItem -LiteralPath $Directory -Force | ForEach-Object Name) 'Release directory'

$verify = foreach ($name in $names) {
    $path = Join-Path $Directory $name
    $file = Get-Item -LiteralPath $path
    $hash = Get-Sha $path
    $record = $metadata.files | Where-Object name -CEQ $name
    if ($file.Length -le 0 -or $file.Length -ne $record.bytes -or $hash -cne $record.sha256 -or
        (Get-Content -Raw -LiteralPath "$path.sha256").Trim() -cne "$hash  $name") {
        throw "SHA-256 or file length mismatch: $name"
    }
    if ($file.Extension -eq '.exe') { Test-Executable $file }
    [pscustomobject]@{ Name = $name; Bytes = $file.Length; SHA256 = $hash }
}

if (-not $storeSubmission) {
    $sevenZip = (Get-Command 7z.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    if (-not $sevenZip) { $sevenZip = Join-Path $env:ProgramFiles '7-Zip/7z.exe' }
    if (-not (Test-Path -LiteralPath $sevenZip -PathType Leaf)) { throw '7-Zip is required to inspect the NSIS payload.' }
    $setupPath = Join-Path $Directory $setup
    $installedName = $appExe
    $listing = @(Invoke-Native -Program $sevenZip -Arguments @('l','-ba','-slt',$setupPath) |
        Where-Object { $_ -match '^Path = ' } | ForEach-Object { $_.Substring(7) })
    $plugins = @('$PLUGINSDIR\System.dll','$PLUGINSDIR\modern-wizard.bmp','$PLUGINSDIR\nsDialogs.dll',
        '$PLUGINSDIR\nsis_tauri_utils.dll','$PLUGINSDIR\StartMenu.dll','$PLUGINSDIR\NSISdl.dll')
    $installerFiles = @($installedName,'Licenses.zip') + $plugins
    if ('uninstall.exe' -in $listing) { $installerFiles += 'uninstall.exe' }
    Assert-Set $installerFiles $listing 'NSIS payload'
    $tempPath = Join-Path ([IO.Path]::GetTempPath()) ('svr-nsis-' + [Guid]::NewGuid().ToString('N'))
    $inspected = New-Item -ItemType Directory -Path $tempPath
    try {
        Invoke-Native -Program $sevenZip -Arguments @('e','-y',("-o" + $inspected.FullName),$setupPath,$installedName,'Licenses.zip') | Out-Null
        $inner = Get-Item -LiteralPath (Join-Path $inspected.FullName $installedName)
        Test-Executable $inner
        if ((Get-Sha $inner.FullName) -cne $metadata.installedExecutableHash -or
            (Get-Sha (Join-Path $inspected.FullName 'Licenses.zip')) -cne (Get-Sha (Join-Path $Directory $legal))) {
            throw 'The NSIS payload differs from the built application or release license archive.'
        }
    }
    finally {
        foreach ($name in @($installedName,'Licenses.zip')) {
            $extracted = Join-Path $inspected.FullName $name
            if (Test-Path -LiteralPath $extracted -PathType Leaf) { Remove-Item -LiteralPath $extracted -Force }
        }
        Remove-Item -LiteralPath $inspected.FullName
    }

    $archive = [IO.Compression.ZipFile]::OpenRead((Join-Path $Directory $zip))
    try {
        $expectedZip = if ($metadata.schema -in @(2,3,4)) {
            @($portable,'README.txt','EULA.txt','THIRD_PARTY_NOTICES.md')
        } else { @($portable,'README.txt','Licenses.zip') }
        Assert-Set $expectedZip @($archive.Entries | ForEach-Object FullName) 'Portable ZIP'
        if ((Get-EntryHash $archive $portable) -cne (Get-Sha (Join-Path $Directory $portable))) {
            throw 'The portable ZIP does not contain the matching portable executable.'
        }
        $legalPath = Join-Path $Directory $legal
        if ($metadata.schema -in @(2,3,4)) {
            $licenses = [IO.Compression.ZipFile]::OpenRead($legalPath)
            try {
                foreach ($doc in 'EULA.txt','THIRD_PARTY_NOTICES.md') {
                    if ((Get-EntryHash $archive $doc) -cne (Get-EntryHash $licenses $doc)) {
                        throw "The portable ZIP document differs from the release license archive: $doc"
                    }
                }
            } finally { $licenses.Dispose() }
            Invoke-Native -Program node -Arguments @('-e',
                'const fs=require("node:fs"); if (!fs.readFileSync(process.argv[1]).includes(fs.readFileSync(process.argv[2]))) process.exit(1)',
                (Join-Path $Directory $portable),$legalPath)
        } elseif ((Get-EntryHash $archive 'Licenses.zip') -cne (Get-Sha $legalPath)) {
            throw 'The portable ZIP license archive differs from the standalone archive.'
        }
        $readme = Read-Entry $archive 'README.txt'
        if (-not $readme.Contains($portable) -or -not $readme.Contains('WebView2 Runtime') -or $readme.Contains('{{')) {
            throw 'The portable README is invalid.'
        }
    }
    finally { $archive.Dispose() }

}
$archive = [IO.Compression.ZipFile]::OpenRead((Join-Path $Directory $legal))
try {
    if ($metadata.privacy -and ((Get-EntryHash $archive 'PRIVACY.md') -cne $metadata.privacy.sha256 -or
        ($metadata.privacy.status -ceq 'Configured' -and !(Read-Entry $archive 'PRIVACY.md').Contains($metadata.privacy.policyUrl)))) {
        throw 'Packaged privacy policy differs from the build record.'
    }
    $legalFiles = @('LICENSE','EULA.txt','PRIVACY.md','THIRD_PARTY_NOTICES.md','LICENSE-v1.0.2-MIT.txt',
        'Rust-Licenses.html','npm-dependencies.json','Rust-dependencies.json')
    if ($metadata.schema -eq 4) {
        $legalFiles += @('MPL-Source.txt','THIRD_PARTY_LICENSES/tauri-npm-MIT.txt','THIRD_PARTY_LICENSES/tauri-npm-APACHE-2.0.txt',
            'THIRD_PARTY_LICENSES/NSIS-3.13-COPYING.txt','THIRD_PARTY_LICENSES/NSISdl-LICENSE.txt',
            'THIRD_PARTY_LICENSES/nsis-tauri-utils-APACHE-2.0.txt','THIRD_PARTY_LICENSES/nsis-tauri-utils-MIT.txt')
        Assert-Set $legalFiles @($archive.Entries | Where-Object Name | ForEach-Object { $_.FullName.Replace('\','/') }) 'License archive'
        $inventory = Read-Entry $archive 'Rust-dependencies.json' | ConvertFrom-Json
        $mpl = Read-Entry $archive 'MPL-Source.txt'
        foreach ($entry in $inventory | Where-Object license -Match '\bMPL-2\.0\b') {
            if (-not $mpl.Contains($entry.source)) { throw "Missing MPL source location for $($entry.name)." }
        }
    } else {
        $legalFiles += @('THIRD_PARTY_LICENSES/LGPL-3.0.txt','THIRD_PARTY_LICENSES/GPL-3.0.txt',
            'lamejs-1.2.1.tgz','Application-Source.zip')
    }
    foreach ($name in $legalFiles) {
        $null = Get-EntryHash $archive $name
    }
    if ($metadata.schema -ne 4) {
      $sourceStream = $archive.GetEntry('Application-Source.zip').Open()
    try {
        $sourceArchive = [IO.Compression.ZipArchive]::new($sourceStream)
        try {
            $sourceEntries = @($sourceArchive.Entries | Where-Object Name | ForEach-Object { $_.FullName -replace '^\./','' })
            Assert-Set @($metadata.source | ForEach-Object name) $sourceEntries 'Corresponding application source'
            foreach ($entry in $sourceArchive.Entries | Where-Object Name) {
                $name = $entry.FullName -replace '^\./',''
                $actual = Get-EntryHash $sourceArchive $entry.FullName
                if ($actual -cne ($metadata.source | Where-Object name -CEQ $name).sha256) {
                    throw "Corresponding application source mismatch: $name"
                }
            }
        } finally { $sourceArchive.Dispose() }
      } finally { $sourceStream.Dispose() }
    }
}
finally { $archive.Dispose() }

if ($metadata.msix) {
    $msixPath = Join-Path $Directory $msix.file
    if ($metadata.schema -eq 4 -and (Get-MsixFamilyName $msixPath) -cne $msix.packageFamilyName) {
        throw 'The Windows Appx Packaging API returned a different Package Family Name.'
    }
    $archive = [IO.Compression.ZipFile]::OpenRead($msixPath)
    try {
        $entries = @($archive.Entries | ForEach-Object { $_.FullName.Replace('\','/') })
        Assert-Set @('AppxManifest.xml','AppxBlockMap.xml','[Content_Types].xml','Assets/StoreLogo.png',
            'Assets/Square44x44Logo.png','Assets/Square150x150Logo.png',$appExe,'Licenses.zip') $entries 'Unsigned MSIX'
        [xml]$appx = Read-Entry $archive 'AppxManifest.xml'
        $app = $appx.Package.Applications.Application
        $device = $appx.Package.Dependencies.TargetDeviceFamily
        if ($appx.Package.Identity.Name -cne $msix.identity -or $appx.Package.Identity.Publisher -cne $msix.publisher -or
            $appx.Package.Properties.PublisherDisplayName -cne $msix.publisherDisplayName -or
            $appx.Package.Identity.Version -cne "$version.0" -or $appx.Package.Identity.ProcessorArchitecture -cne 'x64' -or
            $appx.Package.Properties.DisplayName -cne $info.Product -or $app.VisualElements.DisplayName -cne $info.Product -or
            $device.Name -cne 'Windows.Desktop' -or $device.MinVersion -cne '10.0.19041.0' -or
            $appx.Package.Properties.Logo -cne 'Assets\StoreLogo.png' -or
            $app.VisualElements.Square44x44Logo -cne 'Assets\Square44x44Logo.png' -or
            $app.VisualElements.Square150x150Logo -cne 'Assets\Square150x150Logo.png' -or
            $app.Executable -cne $appExe -or $app.EntryPoint -cne 'Windows.FullTrustApplication' -or
            $appx.Package.Capabilities.DeviceCapability.Name -cne 'microphone' -or
            $appx.Package.Capabilities.Capability.Name -cne 'runFullTrust' -or
            (($storeSubmission -or $metadata.schema -notin @(3,4)) -and $msix.executableHash -cne $metadata.installedExecutableHash) -or
            (Get-EntryHash $archive $appExe) -cne $msix.executableHash -or
            (Get-EntryHash $archive 'Licenses.zip') -cne (Get-Sha (Join-Path $Directory $legal))) {
            throw 'MSIX manifest or payload mismatch.'
        }
        $temporaryExe = Join-Path ([IO.Path]::GetTempPath()) ('svr-msix-' + [Guid]::NewGuid().ToString('N') + '.exe')
        try {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($archive.GetEntry($appExe), $temporaryExe)
            Test-Executable (Get-Item -LiteralPath $temporaryExe)
            if ($metadata.schema -in @(3,4)) {
                Invoke-Native -Program node -Arguments @('-e',
                    'const fs=require("node:fs"); if (fs.readFileSync(process.argv[1]).includes(fs.readFileSync(process.argv[2]))) { console.error("MSIX embeds a duplicate of the packaged license archive."); process.exit(1); }',
                    $temporaryExe,(Join-Path $Directory $legal))
            }
        } finally {
            if (Test-Path -LiteralPath $temporaryExe) { Remove-Item -LiteralPath $temporaryExe }
        }
    } finally { $archive.Dispose() }
}
if ($StoreSignedMsix) {
    if (-not $storeSubmission) { throw 'Provide the matching Store submission output.' }
    if ((Get-MsixFamilyName $StoreSignedMsix) -cne $msix.packageFamilyName) { throw 'Signed MSIX has a different Package Family Name.' }
    Invoke-Native (Find-SdkTool signtool.exe) verify /pa /all $StoreSignedMsix | Out-Host
    $storeSignature = Get-AuthenticodeSignature -LiteralPath $StoreSignedMsix
    if ($storeSignature.Status -ne 'Valid' -or $storeSignature.SignerCertificate.Subject -notmatch '(^|,\s*)O=Microsoft Corporation(,|$)') {
        throw 'A valid Microsoft Store signature is required.'
    }
    $archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $StoreSignedMsix).Path)
    try {
        [xml]$signedManifest = Read-Entry $archive 'AppxManifest.xml'
        $signedVersion = [version]$signedManifest.Package.Identity.Version
        $expectedVersion = [version]$version
        if ($signedManifest.Package.Identity.Name -cne $msix.identity -or
            $signedManifest.Package.Identity.Publisher -cne $msix.publisher -or
            $signedVersion.Major -ne $expectedVersion.Major -or $signedVersion.Minor -ne $expectedVersion.Minor -or
            $signedVersion.Build -ne $expectedVersion.Build -or $signedVersion.Revision -lt 0 -or
            $signedVersion.Revision -gt 65535 -or
            $msix.executableHash -cne $metadata.installedExecutableHash -or
            (Get-EntryHash $archive $appExe) -cne $msix.executableHash -or
            (Get-EntryHash $archive 'Licenses.zip') -cne (Get-Sha (Join-Path $Directory $legal))) {
            throw 'Microsoft Store package differs from the submitted version.'
        }
    } finally { $archive.Dispose() }
    Write-Output "Microsoft Store package SHA-256: $(Get-Sha $StoreSignedMsix)"
}
$verify | Format-Table -AutoSize
