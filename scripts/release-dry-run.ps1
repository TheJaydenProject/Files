# Tries a signed release's order with a throwaway certificate, before any real one
# (review A-I4): files.exe built by `tauri build --no-bundle` is marked as the NSIS
# installer's (mark-bundle-type.ps1) and signed, the installer is made around it and
# signed, and then files.exe must still be the bytes that were signed, with its signature
# intact, and the installer must hold that same files.exe. Unmarked, the bundler writes
# the bundle type into the copy it packs, so every installed files.exe would read as
# tampered while target\release\files.exe still checks out. The certificate is
# self-signed, made in memory and written only to a PFX file in -Work, never to a
# certificate store, and the PFX is deleted at the end. Nothing is published.
# Run from the repository, after the build: release.yml's steps, minus the real signing.
# Usage: release-dry-run.ps1 -Release target\release -Work <empty scratch folder>
param(
  [Parameter(Mandatory = $true)][string]$Release,
  [Parameter(Mandatory = $true)][string]$Work
)
$ErrorActionPreference = 'Stop'

$exe = (Resolve-Path (Join-Path $Release 'files.exe')).Path
$desktop = (Resolve-Path (Join-Path $PSScriptRoot '..\apps\desktop')).Path
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
  Sort-Object FullName | Select-Object -Last 1
if (-not $signtool) { throw 'signtool.exe (Windows SDK) not found.' }
$sevenZip = Join-Path $env:ProgramFiles '7-Zip\7z.exe'
if (-not (Test-Path $sevenZip)) { throw '7-Zip not found: it opens the installer to check its files.exe.' }
New-Item -ItemType Directory -Force $Work | Out-Null

$pfx = Join-Path $Work 'throwaway.pfx'
$password = [guid]::NewGuid().ToString()
$rsa = [Security.Cryptography.RSA]::Create(2048)
$request = [Security.Cryptography.X509Certificates.CertificateRequest]::new(
  'CN=Files release dry run', $rsa,
  [Security.Cryptography.HashAlgorithmName]::SHA256,
  [Security.Cryptography.RSASignaturePadding]::Pkcs1)
$codeSigning = [Security.Cryptography.OidCollection]::new()
[void]$codeSigning.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
$request.CertificateExtensions.Add(
  [Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($codeSigning, $false))
$certificate = $request.CreateSelfSigned([DateTimeOffset]::Now.AddDays(-1), [DateTimeOffset]::Now.AddDays(1))
[IO.File]::WriteAllBytes($pfx,
  $certificate.Export([Security.Cryptography.X509Certificates.X509ContentType]::Pfx, $password))
$thumbprint = $certificate.Thumbprint

# Runs a program, its error output shown as text: Windows PowerShell would otherwise stop
# at the first line a tool writes there (the bundler logs its progress there).
function Invoke-Tool([scriptblock]$Run) {
  $saved = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  try { & $Run 2>&1 | ForEach-Object { "$_" } } finally { $ErrorActionPreference = $saved }
}

function Set-ThrowawaySignature([string]$File) {
  Invoke-Tool { & $signtool.FullName sign /q /f $pfx /p $password /fd SHA256 $File }
  if ($LASTEXITCODE -ne 0) { throw "signtool didn't sign $File." }
}

# Signed by the throwaway certificate, and not changed since: an untrusted root reads as
# UnknownError, which is expected here; HashMismatch means the bytes changed after signing.
function Test-Signature([string]$File) {
  $signature = Get-AuthenticodeSignature $File
  Write-Host ("{0}: {1}, {2}" -f (Split-Path $File -Leaf), $signature.Status, $signature.StatusMessage)
  $isOurs = $null -ne $signature.SignerCertificate -and $signature.SignerCertificate.Thumbprint -eq $thumbprint
  ($signature.Status -in 'Valid', 'UnknownError') -and $isOurs
}

try {
  & (Join-Path $PSScriptRoot 'mark-bundle-type.ps1') -Exe $exe
  Set-ThrowawaySignature $exe
  $signed = (Get-FileHash $exe -Algorithm SHA256).Hash
  Push-Location $desktop
  Invoke-Tool { bunx tauri bundle --bundles nsis }
  $bundled = $LASTEXITCODE
  Pop-Location
  if ($bundled -ne 0) { throw 'tauri bundle failed.' }
  $after = (Get-FileHash $exe -Algorithm SHA256).Hash
  "files.exe SHA-256 when signed:    $signed"
  "files.exe SHA-256 after bundling: $after"
  $isExeIntact = Test-Signature $exe
  if ($after -ne $signed) { throw 'Bundling changed files.exe after it was signed.' }
  if (-not $isExeIntact) { throw "files.exe's signature didn't survive bundling." }

  $installer = Get-Item (Join-Path $Release 'bundle\nsis\*-setup.exe')
  Set-ThrowawaySignature $installer.FullName
  if (-not (Test-Signature $installer.FullName)) { throw "The installer's signature isn't intact." }

  # The files.exe the installer puts on a PC is the one that was signed.
  $inside = Join-Path $Work 'installer'
  Invoke-Tool { & $sevenZip e $installer.FullName -o"$inside" files.exe -r -y } | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "7-Zip couldn't open the installer." }
  $installed = Join-Path $inside 'files.exe'
  $packed = (Get-FileHash $installed -Algorithm SHA256).Hash
  "files.exe SHA-256 in the installer: $packed"
  $isInstalledIntact = Test-Signature $installed
  if ($packed -ne $signed) { throw "The installer holds another files.exe than the one signed." }
  if (-not $isInstalledIntact) { throw "The installer's files.exe isn't signed intact." }
  'Dry run passed: files.exe and the installer stay signed through bundling.'
} finally {
  Remove-Item $pfx -Force -ErrorAction SilentlyContinue
  $certificate.Dispose()
  $rsa.Dispose()
}
