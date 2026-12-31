param(
    [string]$ReleaseDir = (Join-Path $PSScriptRoot '..\target\x86_64-pc-windows-msvc\release'),
    [string]$OutputDir = (Join-Path $PSScriptRoot '..\target\github-release')
)

$ErrorActionPreference = 'Stop'

$manifest = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '..\Cargo.toml')
if ($manifest -notmatch '(?m)^version = "([^"]+)"') { throw 'Cargo.toml에서 버전을 찾을 수 없습니다' }
$version = $Matches[1]
$packageName = "anemone_rs_v$version.zip"
$hookPackageName = "anemone_rs_hook_v$version.zip"
$updateName = 'anemone_rs-x86_64-pc-windows-msvc.exe'
$appEntry = 'anemone_rs.exe'
$hookEntries = @(
    'hook/x64/lunahook_rs64.dll'
    'hook/x86/lunahook_rs32.dll'
    'hook/x86/anemone_inject32.exe'
)

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = (Resolve-Path $OutputDir).Path

$hookFiles = [ordered]@{}
foreach ($name in $hookEntries) {
    $hookFiles[$name] = [System.IO.File]::ReadAllBytes((Resolve-Path (Join-Path $ReleaseDir $name)).Path)
}
$appFiles = [ordered]@{
    $appEntry = [System.IO.File]::ReadAllBytes((Resolve-Path (Join-Path $ReleaseDir $appEntry)).Path)
}
foreach ($name in $hookEntries) { $appFiles[$name] = $hookFiles[$name] }
if (Test-Path -LiteralPath (Join-Path $PSScriptRoot '..\src\translation\local_engine.rs')) {
    $engineFiles = & (Join-Path $PSScriptRoot 'bundled-engine.ps1')
    foreach ($name in $engineFiles.Keys) { $appFiles[$name] = $engineFiles[$name] }
    Write-Host "로컬 엔진 파일: $($engineFiles.Count)개"
} else {
    Write-Host '로컬 엔진 모듈 없음 - 엔진 없이 묶음.'
}

function Read-Entry($Archive, [string]$Name) {
    $entry = $Archive.GetEntry($Name)
    if (-not $entry) { throw "압축 파일에 없습니다: $Name" }
    $memory = [System.IO.MemoryStream]::new()
    $content = $entry.Open()
    try { $content.CopyTo($memory) } finally { $content.Dispose() }
    , $memory.ToArray()
}

function Get-Sha256([byte[]]$Bytes) {
    [Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
}

function Write-Package([string]$Name, $Files) {
    $path = Join-Path $OutputDir $Name
    $unverified = "$path.unverified"
    $stream = [System.IO.File]::Create($unverified)
    try {
        $archive = [System.IO.Compression.ZipArchive]::new($stream, [System.IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($entryName in $Files.Keys) {
                $entry = $archive.CreateEntry($entryName, [System.IO.Compression.CompressionLevel]::SmallestSize)
                $content = $entry.Open()
                try { $content.Write($Files[$entryName]) } finally { $content.Dispose() }
            }
        } finally {
            $archive.Dispose()
        }
    } finally {
        $stream.Dispose()
    }

    $archive = [System.IO.Compression.ZipFile]::OpenRead($unverified)
    try {
        if ($archive.Entries.Count -ne $Files.Count) { throw "압축 파일의 파일 수가 다릅니다: $Name" }
        foreach ($entryName in $Files.Keys) {
            if ((Get-Sha256 (Read-Entry $archive $entryName)) -ne (Get-Sha256 $Files[$entryName])) {
                throw "압축 파일의 내용이 다릅니다: $Name/$entryName"
            }
        }
    } finally {
        $archive.Dispose()
    }
    Move-Item -Force -LiteralPath $unverified -Destination $path
}

$app = $appFiles[$appEntry]
$appText = [Text.Encoding]::Latin1.GetString($app)
if (-not $appText.Contains("AnemoneRS/$version")) { throw "실행 파일의 버전이 $version 이 아닙니다" }
foreach ($name in $hookEntries) {
    $line = "$(Get-Sha256 $hookFiles[$name])  $($name.Substring('hook/'.Length))"
    if (-not $appText.Contains($line)) { throw "실행 파일이 기대하는 후킹 파일과 다릅니다: $name" }
    Write-Host "실행 파일의 기대값과 같음: $name"
}

Write-Package $packageName $appFiles
Write-Package $hookPackageName $hookFiles
[System.IO.File]::WriteAllBytes((Join-Path $OutputDir $updateName), $app)
[System.IO.File]::WriteAllText((Join-Path $OutputDir "$updateName.sha256"), "$(Get-Sha256 $app)  $updateName`n")
Write-Host "릴리스 파일: $OutputDir"
