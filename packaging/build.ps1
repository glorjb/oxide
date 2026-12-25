# Builds the release files into dist\: a portable zip, an installer and their checksums.
# The installer needs WiX 5: dotnet tool install --global wix --version 5.0.2
param([string]$Wix = 'wix', [switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
if (-not $SkipBuild) {
    cargo build --release -p oxide-desktop -p oxide-cli
    if ($LASTEXITCODE) { throw 'the build failed' }
}

$dist = Join-Path $root 'dist'
$files = Join-Path $dist "oxide-$version"
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Force $files | Out-Null
Copy-Item target\release\oxide.exe, target\release\ox.exe $files
Copy-Item LICENSE (Join-Path $files 'LICENSE.txt')

Compress-Archive -Path "$files\*" -DestinationPath "$dist\oxide-$version-windows-x64-portable.zip"
& $Wix build packaging\oxide.wxs -arch x64 -d "Version=$version" -d "Files=$files" -d 'Assets=assets' -pdbtype none -o "$dist\oxide-$version-windows-x64.msi"
if ($LASTEXITCODE) { throw 'the installer could not be built' }
Remove-Item $files -Recurse -Force

Get-ChildItem $dist -File | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name
} | Set-Content "$dist\SHA256SUMS.txt" -Encoding ascii
Get-ChildItem $dist | Select-Object Name, Length
