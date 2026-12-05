[CmdletBinding()]
param([Parameter(Mandatory)][string]$Path)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'release-common.ps1')
$thumbprint = $env:SVR_SIGNING_THUMBPRINT
$timestamp = $env:SVR_TIMESTAMP_URL
if ($thumbprint -notmatch '^[0-9A-Fa-f]{40}$' -or $timestamp -notmatch '^https?://[^\s]+$') {
    throw 'Set SVR_SIGNING_THUMBPRINT and the CA RFC 3161 SVR_TIMESTAMP_URL.'
}
$cert = Get-Item -LiteralPath "Cert:/CurrentUser/My/$thumbprint"
if ($cert.Subject -eq $cert.Issuer -or -not $cert.HasPrivateKey -or '1.3.6.1.5.5.7.3.3' -notin $cert.EnhancedKeyUsageList.ObjectId) {
    throw 'Provide a CA-issued OV certificate with a usable code-signing key.'
}
Invoke-Native (Find-SdkTool signtool.exe) sign /sha1 $thumbprint /s My /fd SHA256 /tr $timestamp /td SHA256 $Path
Assert-CodeSignature $Path $thumbprint
