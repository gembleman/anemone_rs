$ErrorActionPreference = 'Stop'

$version = '0.9.10'
$sha256 = 'eb9d89b80b128e86ef0054e81f4fee886ace8c570574a8152c94608fe118fb09'
$asset = "hdTrans-$version-windows.zip"
$source = "https://github.com/sokcuri/hdTrans/tree/v$version"
$files = @(
    'hdTransEngine.dll'
    'hdtrans-data/'
    'LICENSE'
    'NOTICE'
    'THIRD-PARTY-NOTICES.txt'
)

$cache = Join-Path $PSScriptRoot '..\target\engine-package'
New-Item -ItemType Directory -Force -Path $cache | Out-Null
$package = Join-Path (Resolve-Path $cache).Path $asset
if (-not (Test-Path -LiteralPath $package)) {
    Invoke-WebRequest -Uri "https://github.com/sokcuri/hdTrans/releases/download/v$version/$asset" -OutFile "$package.partial"
    Move-Item -Force -LiteralPath "$package.partial" -Destination $package
}
$actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $package).Hash.ToLowerInvariant()
if ($actual -ne $sha256) { throw "엔진 패키지의 해시가 다릅니다: $actual" }

$archive = [System.IO.Compression.ZipFile]::OpenRead($package)
try {
    $entries = [ordered]@{}
    foreach ($entry in $archive.Entries) {
        $name = $entry.FullName.Replace('\', '/')
        if ($name.EndsWith('/')) { continue }
        $wanted = $files | Where-Object { $name -ceq $_ -or ($_.EndsWith('/') -and $name.StartsWith($_)) }
        if (-not $wanted) { continue }
        $memory = [System.IO.MemoryStream]::new()
        $content = $entry.Open()
        try { $content.CopyTo($memory) } finally { $content.Dispose() }
        $entries["hdTrans/$name"] = $memory.ToArray()
    }
} finally {
    $archive.Dispose()
}
foreach ($file in $files) {
    if (-not ($entries.Keys | Where-Object { $_.StartsWith("hdTrans/$file") })) { throw "엔진 패키지에 없습니다: $file" }
}
$entries['hdTrans/SOURCE.txt'] = [Text.Encoding]::UTF8.GetBytes(
    "hdTrans $version`r`n이 폴더의 파일은 원본 그대로입니다. 라이선스: AGPL-3.0-only (LICENSE)`r`n소스 코드: $source`r`n")
$entries
