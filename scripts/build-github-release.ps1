$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$worktreeRoot = Split-Path -Parent $repoRoot
$projectRoot = Split-Path -Parent (Split-Path -Parent $worktreeRoot)
$remaps = [ordered]@{
    $env:USERPROFILE = 'home'
    (Join-Path $projectRoot 'forked_repo') = 'forked_repo'
    (Join-Path $worktreeRoot 'eztrans_scratch') = 'eztrans_scratch'
    $repoRoot = 'anemone_rs'
}
$flags = @($remaps.GetEnumerator() | ForEach-Object { "--remap-path-prefix=$($_.Key)=$($_.Value)" })
$flags += '-Clink-arg=/PDBALTPATH:%_PDB%'

$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousCFlags = $env:CFLAGS
$previousRelease = $env:ANEMONE_GITHUB_RELEASE
Push-Location $repoRoot
try {
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    $env:CFLAGS = "$previousCFlags -d1trimfile:$env:USERPROFILE".Trim()
    $env:ANEMONE_GITHUB_RELEASE = '1'
    cargo build --release --locked --config 'profile.release.lto=true' --config 'profile.release.codegen-units=1' @args
    if ($LASTEXITCODE -ne 0) { throw "GitHub 릴리스 빌드 실패 (exit $LASTEXITCODE)" }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    $env:CFLAGS = $previousCFlags
    $env:ANEMONE_GITHUB_RELEASE = $previousRelease
    Pop-Location
}

$releaseDir = Join-Path $repoRoot 'target\x86_64-pc-windows-msvc\release'
$binaries = @(
    'anemone_rs.exe'
    'hook\x64\lunahook_rs64.dll'
    'hook\x86\lunahook_rs32.dll'
    'hook\x86\anemone_inject32.exe'
)
$personalPaths = @($env:USERPROFILE, $env:USERPROFILE.Replace('\', '/'))
foreach ($name in $binaries) {
    $bytes = [System.IO.File]::ReadAllBytes((Join-Path $releaseDir $name))
    foreach ($encoding in [Text.Encoding]::Latin1, [Text.Encoding]::Unicode) {
        $text = $encoding.GetString($bytes)
        foreach ($path in $personalPaths) {
            if ($text.Contains($path, [StringComparison]::OrdinalIgnoreCase)) {
                throw "개인 경로가 들어 있습니다: $name"
            }
        }
    }
    Write-Host "개인 경로 없음: $name"
}

& (Join-Path $PSScriptRoot 'verify-release.ps1')

& (Join-Path $PSScriptRoot 'package-github-release.ps1')
