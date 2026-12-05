#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][ValidatePattern('^[A-Fa-f0-9]{40}$')][string]$TestThumbprint,
    [Parameter(Mandatory)][string]$Output
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'release-common.ps1')
$Directory = (Resolve-Path -LiteralPath $Directory).Path
$metadata = Get-Content -Raw -LiteralPath (Join-Path $Directory 'release-build.json') | ConvertFrom-Json
if ($metadata.mode -cne 'Unsigned' -or $metadata.msix.purpose -cne 'LocalTest' -or
    $metadata.msix.publisher -cne 'CN=Simple Voice Recorder Local Test') {
    throw 'Only an unsigned local test MSIX can use this signing procedure.'
}
$Output = [IO.Path]::GetFullPath($Output)
if (-not $Output.EndsWith('-local-signed.msix', [StringComparison]::OrdinalIgnoreCase) -or
    (Test-Path -LiteralPath $Output) -or (Test-Path -LiteralPath "$Output.sha256") -or
    $Output.StartsWith($Directory.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Use a new *-local-signed.msix path outside the verified unsigned artifacts folder.'
}
& (Join-Path $PSScriptRoot 'verify-release.ps1') -Directory $Directory
$cert = Get-Item -LiteralPath "Cert:/CurrentUser/My/$TestThumbprint"
if ($cert.Subject -cne $metadata.msix.publisher -or $cert.Issuer -cne $cert.Subject -or
    -not $cert.HasPrivateKey -or '1.3.6.1.5.5.7.3.3' -notin $cert.EnhancedKeyUsageList.ObjectId) {
    throw 'Use a self-signed test certificate with the matching LocalTest publisher and a code-signing private key.'
}
Copy-Item -LiteralPath (Join-Path $Directory $metadata.msix.file) -Destination $Output
try {
    $signTool = Find-SdkTool signtool.exe
    Invoke-Native $signTool sign /sha1 $TestThumbprint /s My /fd SHA256 $Output
    Invoke-Native $signTool verify /pa /all $Output
    $signature = Get-AuthenticodeSignature -LiteralPath $Output
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $TestThumbprint) {
        throw 'The local package does not have the expected trusted test signature.'
    }
    [IO.File]::WriteAllText("$Output.sha256", "$(Get-Sha $Output)  $([IO.Path]::GetFileName($Output))`n")
} catch {
    Remove-Item -LiteralPath $Output
    throw
}
