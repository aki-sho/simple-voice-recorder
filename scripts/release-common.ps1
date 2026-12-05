function Invoke-Native {
    param([string]$Program, [Parameter(ValueFromRemainingArguments)][string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program exited with code $LASTEXITCODE." }
}

function Get-Sha([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Find-SdkTool([string]$Name) {
    $tool = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($tool) { return $tool.Source }
    $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10'
    $candidate = Get-ChildItem (Join-Path $sdk 'bin') -Directory |
        Where-Object { $_.Name -match '^10\.' } | Sort-Object { [version]$_.Name } -Descending |
        ForEach-Object { Join-Path $_.FullName "x64/$Name" } |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    if (-not $candidate) { $candidate = Join-Path $sdk "App Certification Kit/$Name" }
    if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) { throw "Windows SDK tool $Name was not found." }
    return $candidate
}

function Assert-CodeSignature([string]$Path, [string]$Thumbprint) {
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($signature.Status -ne 'Valid' -or -not $signature.TimeStamperCertificate -or
        $signature.SignerCertificate.Subject -eq $signature.SignerCertificate.Issuer -or
        ($Thumbprint -and $signature.SignerCertificate.Thumbprint -ne $Thumbprint)) {
        throw "Trusted, timestamped signature verification failed for $Path ($($signature.Status))."
    }
    Invoke-Native (Find-SdkTool signtool.exe) verify /pa /all /tw $Path | Out-Host
}

function Get-ReleaseIdentity([string]$Root) {
    $package = Get-Content -Raw -LiteralPath (Join-Path $Root 'package.json') | ConvertFrom-Json
    $lock = Get-Content -Raw -LiteralPath (Join-Path $Root 'package-lock.json') | ConvertFrom-Json -AsHashtable
    $tauri = Get-Content -Raw -Encoding utf8 -LiteralPath (Join-Path $Root 'src-tauri/tauri.conf.json') | ConvertFrom-Json
    $cargo = Get-Content -Raw -LiteralPath (Join-Path $Root 'src-tauri/Cargo.toml')
    $cargoLock = Get-Content -Raw -LiteralPath (Join-Path $Root 'src-tauri/Cargo.lock')
    $version = $package.version
    $escaped = [regex]::Escape($version)
    $packageName = [regex]::Escape($package.name)
    $binaryName = [regex]::Escape($tauri.mainBinaryName)
    if ($version -notmatch '^\d+\.\d+\.\d+$' -or $package.artifactName -notmatch '^[A-Za-z0-9-]+$' -or
        $package.artifactName -cne $package.displayName.Replace(' ', '-') -or $lock.name -cne $package.name -or
        $lock.packages[''].name -cne $package.name -or $tauri.mainBinaryName -cnotmatch '^[a-z0-9-]+$' -or
        $package.displayName -cne $tauri.productName -or $lock.version -cne $version -or
        $lock.packages[''].version -cne $version -or $tauri.version -cne $version -or
        $lock.packages[''].license -cne $package.license -or
        $cargo -cnotmatch "(?m)^\[package\]\r?\nname = `"$packageName`"\r?\nversion = `"$escaped`"\r?$" -or
        $cargo -cnotmatch "(?m)^\[\[bin\]\]\r?\nname = `"$binaryName`"\r?$" -or
        $cargoLock -cnotmatch "(?m)^name = `"$packageName`"\r?\nversion = `"$escaped`"\r?$") {
        throw 'The version, name or license metadata is inconsistent.'
    }
    [pscustomobject]@{
        Version = $version; Product = $tauri.productName; Publisher = $tauri.bundle.publisher
        Binary = $tauri.mainBinaryName; Artifact = $package.artifactName
    }
}

function Write-Json([string]$Path, $Value) {
    [IO.File]::WriteAllText($Path, ($Value | ConvertTo-Json -Depth 10), [Text.UTF8Encoding]::new($false))
}

function Test-PublicHttps([string]$Value) {
    $uri = $null
    [Uri]::TryCreate($Value, [UriKind]::Absolute, [ref]$uri) -and $uri.Scheme -eq 'https' -and
        $uri.Host.Contains('.') -and -not $uri.IsLoopback -and -not $uri.UserInfo -and $Value -notmatch '[\s<>]'
}

function Get-PrivacyPublication {
    $contact = ([string]$env:SVR_PRIVACY_CONTACT).Trim()
    $policyUrl = ([string]$env:SVR_PRIVACY_POLICY_URL).Trim()
    if (!$contact -and !$policyUrl) { return [pscustomobject]@{ configured = $false; contact = ''; policyUrl = '' } }
    if (!(Test-PublicHttps $policyUrl) -or
        (!(Test-PublicHttps $contact) -and $contact -notmatch '^[a-zA-Z0-9.!#$%&*+/=?^_`{|}~+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}$')) {
        throw 'Set SVR_PRIVACY_CONTACT to a public email address or HTTPS contact page, and SVR_PRIVACY_POLICY_URL to the public HTTPS privacy policy.'
    }
    [pscustomobject]@{ configured = $true; contact = $contact; policyUrl = $policyUrl }
}

function Get-StoreProduct([string]$Root, [string]$Version) {
    [xml]$manifest = Get-Content -Raw -Encoding utf8 -LiteralPath (Join-Path $Root 'packaging/AppxManifest.xml')
    $product = Get-Content -Raw -LiteralPath (Join-Path $Root 'packaging/store-product.json') | ConvertFrom-Json
    $identity = $manifest.Package.Identity
    $display = $manifest.Package.Properties.PublisherDisplayName
    $productName = $manifest.Package.Properties.DisplayName
    if ([string]::IsNullOrWhiteSpace($product.reservedName) -or $productName -cne $product.reservedName -or
        $manifest.Package.Applications.Application.VisualElements.DisplayName -cne $product.reservedName) {
        throw 'The manifest display names must exactly match the Store reservation recorded in packaging/store-product.json.'
    }
    if ($identity.Version -cne "$Version.0" -or $identity.Name -notmatch '^[a-zA-Z0-9.-]{3,50}$' -or
        $identity.Name -eq 'SimpleVoiceRecorder.LocalTest' -or $identity.Publisher -notmatch '^CN=.+$' -or
        [string]::IsNullOrWhiteSpace($display) -or $product.packageFamilyName -cnotmatch ('^' + [regex]::Escape($identity.Name) + '_[a-z0-9]{13}$') -or
        $product.storeId -cnotmatch '^[0-9A-Z]{12}$') {
        throw 'Invalid or inconsistent Partner Center product identity.'
    }
    if (($env:SVR_MSIX_IDENTITY -and $env:SVR_MSIX_IDENTITY -cne $identity.Name) -or
        ($env:SVR_MSIX_PUBLISHER -and $env:SVR_MSIX_PUBLISHER -cne $identity.Publisher) -or
        ($env:SVR_MSIX_PUBLISHER_DISPLAY_NAME -and $env:SVR_MSIX_PUBLISHER_DISPLAY_NAME -cne $display)) {
        throw 'Configured Store identity differs from the committed manifest values.'
    }
    [pscustomobject]@{ identity = $identity.Name; publisher = $identity.Publisher; publisherDisplayName = $display
        packageFamilyName = $product.packageFamilyName; storeId = $product.storeId }
}

function Get-MsixFamilyName([string]$Path) {
    if (-not ('SvrMsixIdentity' -as [type])) {
        Add-Type -Path (Join-Path $PSScriptRoot 'MsixIdentity.cs')
    }
    [SvrMsixIdentity]::ReadFamilyName((Resolve-Path -LiteralPath $Path).Path)
}
