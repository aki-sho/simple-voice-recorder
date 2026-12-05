[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Stage
)

$ErrorActionPreference = 'Stop'
$Stage = [IO.Path]::GetFullPath($Stage)
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. (Join-Path $PSScriptRoot 'release-common.ps1')
$legal = Join-Path $Stage 'licenses'
$null = New-Item -ItemType Directory -Path $legal
$npmLicense = Join-Path $legal 'THIRD_PARTY_LICENSES'
Copy-Item -LiteralPath (Join-Path $root 'THIRD_PARTY_LICENSES') -Destination $npmLicense -Recurse
foreach ($name in 'LICENSE', 'EULA.txt', 'THIRD_PARTY_NOTICES.md', 'packaging/PRIVACY.md', 'docs/LICENSE-v1.0.2-MIT.txt') {
    Copy-Item -LiteralPath (Join-Path $root $name) -Destination $legal
}
$publication = Get-PrivacyPublication
if ($publication.configured) {
    $policy = Join-Path $legal 'PRIVACY.md'
    [IO.File]::AppendAllText($policy, "`n## Privacy contact / 個人情報に関する問い合わせ先`n`n" +
        "$($publication.contact)`n`n## Published policy / 公開 URL`n`n$($publication.policyUrl)`n")
}

$lock = Get-Content -Raw -LiteralPath (Join-Path $root 'package-lock.json') | ConvertFrom-Json -AsHashtable
$approvedNpm = @('MIT', 'ISC', 'MIT OR Apache-2.0', 'Apache-2.0 OR MIT', '(Apache-2.0 OR MIT)')
$inventory = foreach ($entry in $lock.packages.GetEnumerator() | Where-Object Key) {
    $licenses = $entry.Value.license
    if ($licenses -notin $approvedNpm -or $entry.Key -match '(^|/)(lamejs|use-strict)$') {
        throw "Review the npm license for $($entry.Key) ($licenses)."
    }
    [pscustomobject]@{ package = $entry.Key; version = $entry.Value.version; license = $licenses }
}
[IO.File]::WriteAllText((Join-Path $legal 'npm-dependencies.json'), (ConvertTo-Json -InputObject @($inventory)))
foreach ($name in 'MIT', 'APACHE-2.0') {
    Copy-Item -LiteralPath (Join-Path $root "node_modules/@tauri-apps/cli/LICENSE-$name") -Destination (Join-Path $npmLicense "tauri-npm-$name.txt")
}

$cargoMetadata = (Invoke-Native -Program cargo -Arguments @('metadata','--manifest-path',
    (Join-Path $root 'src-tauri/Cargo.toml'),'--format-version','1','--locked','--all-features') |
    Out-String | ConvertFrom-Json)
$rustInventory = @($cargoMetadata.packages | Where-Object source | Sort-Object name,version | ForEach-Object {
    if (-not $_.license) { throw "Review the Rust license for $($_.name) $($_.version)." }
    [pscustomobject]@{
        name = $_.name; version = $_.version; license = $_.license; repository = $_.repository
        source = "https://static.crates.io/crates/$($_.name)/$($_.name)-$($_.version).crate"
    }
})
Write-Json (Join-Path $legal 'Rust-dependencies.json') $rustInventory
$mpl = @($rustInventory | Where-Object { $_.license -match '\bMPL-2\.0\b' })
$mplNotice = @('Mozilla Public License 2.0 source availability', '',
    'For the unmodified MPL-covered components, the corresponding source is available',
    'under MPL-2.0 from these versioned public registry archives. Each archive includes',
    'the upstream notices and contains its license or identifies its license terms.',
    'See https://www.mozilla.org/MPL/2.0/ for the Mozilla Public License.', '')
$mplNotice += @($mpl | ForEach-Object { "$($_.name) $($_.version) $($_.source)" })
[IO.File]::WriteAllLines((Join-Path $legal 'MPL-Source.txt'), [string[]]$mplNotice)

Push-Location (Join-Path $root 'src-tauri')
try {
    Invoke-Native -Program cargo-about -Arguments @('about','generate','--locked','--fail','--output-file',(Join-Path $legal 'Rust-Licenses.html'),(Join-Path $root 'packaging/rust-licenses.hbs'))
}
finally { Pop-Location }

Compress-Archive -Path (Join-Path $legal '*') -DestinationPath (Join-Path $Stage 'Licenses.zip') -CompressionLevel Optimal
