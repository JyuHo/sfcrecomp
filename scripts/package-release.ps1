# Construit un paquet de release Windows : binaire + README/LICENSE/docs.
# Usage : pwsh -File scripts/package-release.ps1 [-OutDir dist] [-Target windows-x86_64]
param(
    [string]$OutDir = "dist",
    [string]$Target = "windows-x86_64"
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $Root

if ($env:SKIP_BUILD -ne "1") {
    cargo build --release -p sfcrecomp-cli --locked
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$Bin = Join-Path $Root "target\release\sfcrecomp.exe"
if (!(Test-Path $Bin)) {
    throw "package-release: binaire introuvable : $Bin"
}

$Version = ((& $Bin --version) -split "\s+")[1]
$Name = "sfcrecomp-$Version-$Target"
$OutAbs = if ([System.IO.Path]::IsPathRooted($OutDir)) { $OutDir } else { Join-Path $Root $OutDir }
New-Item -ItemType Directory -Force -Path $OutAbs | Out-Null
$Stage = Join-Path $OutAbs $Name
$Zip = Join-Path $OutAbs "$Name.zip"

if (Test-Path $Stage) { Remove-Item $Stage -Recurse -Force }
if (Test-Path $Zip) { Remove-Item $Zip -Force }
if (Test-Path "$Zip.sha256") { Remove-Item "$Zip.sha256" -Force }

New-Item -ItemType Directory -Force -Path $Stage | Out-Null
Copy-Item $Bin (Join-Path $Stage "sfcrecomp.exe")
Copy-Item (Join-Path $Root "README.md") $Stage
Copy-Item (Join-Path $Root "LICENSE") $Stage
$LicencesDest = Join-Path $Stage "licences"
New-Item -ItemType Directory -Force -Path $LicencesDest | Out-Null
Copy-Item (Join-Path $Root "crates\sfcrecomp-frontend\assets\fonts\*-OFL.txt") $LicencesDest
$DocsDest = Join-Path $Stage "docs"
New-Item -ItemType Directory -Force -Path $DocsDest | Out-Null
Copy-Item (Join-Path $Root "docs\*") $DocsDest -Recurse -Force

Compress-Archive -Path (Join-Path $Stage "*") -DestinationPath $Zip -CompressionLevel Optimal
Remove-Item $Stage -Recurse -Force
$Hash = (Get-FileHash $Zip -Algorithm SHA256).Hash.ToLower()
Set-Content -Path "$Zip.sha256" -Value "$Hash  $Name.zip" -Encoding ascii
Write-Host "Paquet Windows : $Zip"
Write-Host "Empreinte      : $Zip.sha256"
