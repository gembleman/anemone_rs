$ErrorActionPreference = 'Stop'

$releaseDir = Join-Path $PSScriptRoot '..\target\x86_64-pc-windows-msvc\release'
$manifests = @(Get-ChildItem -Path (Join-Path $releaseDir '*\SHA256SUMS') -File)
foreach ($file in $manifests) {
    $engineDir = $file.DirectoryName
    $manifest = $file.FullName
    foreach ($line in Get-Content -LiteralPath $manifest -Encoding UTF8) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $parts = $line.Trim() -split '\s+', 2
        if ($parts.Count -ne 2) { throw "Invalid checksum line: $line" }
        $expected = $parts[0].ToLowerInvariant()
        $path = Join-Path $engineDir $parts[1].TrimStart('*')
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "Asset missing: $($parts[1])"
        }
        $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
        if ($actual -ne $expected) {
            throw "Asset checksum mismatch: $($parts[1])"
        }
    }
    Write-Host 'Asset checksums verified.'
}
if ($manifests.Count -eq 0) {
    Write-Host '엔진 체크섬 파일 없음 - 체크섬 검증 건너뜀.'
}

$exe = Join-Path $releaseDir 'anemone_rs.exe'
$bytes = [System.IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $exe))
$peOffset = [BitConverter]::ToInt32($bytes, 0x3c)
$signature = [Text.Encoding]::ASCII.GetString($bytes, $peOffset, 4)
if ($signature -ne "PE`0`0") { throw 'Invalid PE signature' }
$subsystem = [BitConverter]::ToUInt16($bytes, $peOffset + 0x5c)
if ($subsystem -ne 2) {
    throw "Expected Windows GUI subsystem (2), found $subsystem"
}
Write-Host 'Windows GUI PE subsystem verified.'
