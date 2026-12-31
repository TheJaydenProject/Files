# Checks each file carries a valid Authenticode signature with a timestamp (DESIGN B-1),
# the policy `signtool verify /pa` applies. The release workflow runs it on the handoff
# stub, files.exe, the copy of files.exe inside the installer, and the installer before it
# publishes them.
#
#   ./scripts/check-signatures.ps1 <file> [<file> ...]
#
# A signature without a timestamp stops being valid when its certificate expires, so it
# counts as missing.
param([Parameter(Mandatory = $true, ValueFromRemainingArguments = $true)][string[]]$Paths)

$missing = 0
foreach ($path in $Paths) {
  $signature = Get-AuthenticodeSignature -LiteralPath $path
  $isValid = $signature.Status -eq 'Valid'
  $isTimestamped = $null -ne $signature.TimeStamperCertificate
  if ($isValid -and $isTimestamped) {
    "signed      ${path}: $($signature.SignerCertificate.Subject)"
    continue
  }
  $missing++
  if ($isValid) {
    "NOT SIGNED  ${path}: no timestamp, so the signature ends with its certificate"
  } elseif ($signature.Status -eq 'NotSigned') {
    # PowerShell's own message for this one is about running scripts.
    "NOT SIGNED  ${path}: it carries no signature"
  } else {
    "NOT SIGNED  ${path}: $($signature.Status). $($signature.StatusMessage)"
  }
}
if ($missing -gt 0) {
  "$missing of $($Paths.Count) files lack a valid, timestamped signature."
  exit 1
}
exit 0
