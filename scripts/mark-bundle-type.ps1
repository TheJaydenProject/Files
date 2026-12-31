# Writes the NSIS bundle type into files.exe the way `tauri bundle --bundles nsis` would,
# so files.exe can be signed before the installer is made (review A-I4). tauri-utils keeps
# the type in the string __TAURI_BUNDLE_TYPE_VAR_UNK, which the updater reads at run time;
# the bundler rewrites it to _NSS inside files.exe, which breaks a signature made before.
# Written here first, the bundler finds nothing to rewrite and leaves the signed bytes
# alone (it warns "Failed to add bundler type to the binary", which is expected).
# Usage: mark-bundle-type.ps1 -Exe target\release\files.exe
param([Parameter(Mandatory = $true)][string]$Exe)
$ErrorActionPreference = 'Stop'

$unknown = '__TAURI_BUNDLE_TYPE_VAR_UNK'
$nsis = '__TAURI_BUNDLE_TYPE_VAR_NSS'
$path = (Resolve-Path $Exe).Path
$bytes = [IO.File]::ReadAllBytes($path)
# Latin-1 maps each byte to one character, so string offsets are byte offsets.
$text = [Text.Encoding]::GetEncoding(28591).GetString($bytes)
$found = @()
$at = $text.IndexOf($unknown, [StringComparison]::Ordinal)
while ($at -ge 0) {
  $found += $at
  $at = $text.IndexOf($unknown, $at + $unknown.Length, [StringComparison]::Ordinal)
}
if ($found.Count -ne 1) {
  $marked = $text.IndexOf($nsis, [StringComparison]::Ordinal) -ge 0
  if ($found.Count -eq 0 -and $marked) { throw "$path already says NSIS." }
  throw "$path holds the bundle type marker $($found.Count) times, not once: has tauri-utils changed it?"
}
$replacement = [Text.Encoding]::ASCII.GetBytes($nsis)
[Array]::Copy($replacement, 0, $bytes, $found[0], $replacement.Length)
[IO.File]::WriteAllBytes($path, $bytes)
"files.exe marked as the NSIS installer's (offset $($found[0]))"
