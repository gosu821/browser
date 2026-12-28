# Chạy trên Windows: biên dịch rồi tạo target\dist\Oxide-<phiên bản>-windows-x64.zip.
# Máy đích cần WebView2 Runtime, có sẵn trên Windows 11 và Windows 10 đã cập nhật.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')

# Gắn sẵn thư viện C để máy đích không cần cài Visual C++ Redistributable.
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'Biên dịch thất bại' }

$program = (Resolve-Path 'target\release\oxide.exe').Path
# build.rs chỉ cảnh báo khi không gắn được biểu tượng; bản phát hành thì phải có.
if ((Get-Item $program).VersionInfo.ProductName -ne 'Oxide') {
    throw 'Tệp chạy thiếu biểu tượng và thông tin phiên bản'
}
$content = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($program))
if ($content.Contains('VCRUNTIME140.dll')) {
    throw 'Tệp chạy vẫn cần Visual C++ Redistributable'
}

$metadata = cargo metadata --no-deps --format-version 1
if ($LASTEXITCODE -ne 0) { throw 'Không đọc được phiên bản' }
$package = $metadata | ConvertFrom-Json |
    Select-Object -ExpandProperty packages | Where-Object name -eq 'browser-ui'
$dist = 'target\dist'
$archive = Join-Path $dist "Oxide-$($package.version)-windows-x64.zip"
New-Item -ItemType Directory -Force $dist | Out-Null
Compress-Archive -Force -Path $program -DestinationPath $archive
Get-Item $archive
