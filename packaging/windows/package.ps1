# Chạy trên Windows: biên dịch rồi tạo target\dist\Oxide-<phiên bản>-windows-x64.zip.
# Máy đích cần WebView2 Runtime, có sẵn trên Windows 11 và Windows 10 đã cập nhật.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'Biên dịch thất bại' }

$package = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json |
    Select-Object -ExpandProperty packages | Where-Object name -eq 'browser-ui'
$dist = 'target\dist'
$archive = Join-Path $dist "Oxide-$($package.version)-windows-x64.zip"
New-Item -ItemType Directory -Force $dist | Out-Null
Compress-Archive -Force -Path 'target\release\oxide.exe' -DestinationPath $archive
Get-Item $archive
