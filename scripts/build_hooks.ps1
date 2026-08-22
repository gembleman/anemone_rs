param(
    [ValidateSet("release", "debug")]
    [string]$Profile = "release",
    [ValidateSet("", "x86_64", "i686")]
    [string]$TripleFilter = ""
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$lunahookDir = Join-Path $repoRoot "..\eztrans_scratch\lunahook_rs" | Resolve-Path

function Build-HookTargets {
    param([string]$Triple)

    Write-Host "=== [$Triple] lunahook_rs (cdylib) 빌드 ==="
    Push-Location $lunahookDir
    try {
        cargo build --target $Triple --$Profile
        if ($LASTEXITCODE -ne 0) { throw "lunahook_rs 빌드 실패 ($Triple)" }
    } finally {
        Pop-Location
    }

    $lunahookDll = Join-Path $lunahookDir "target\$Triple\$Profile\lunahook_rs.dll"
    if (-not (Test-Path $lunahookDll)) {
        throw "cdylib 산출물이 없습니다: $lunahookDll"
    }

    $archFolder = if ($Triple.StartsWith("x86_64")) { "x64" } else { "x86" }
    $hostTree = Join-Path $repoRoot "target\x86_64-pc-windows-msvc\$Profile"
    $destDir = Join-Path $hostTree "hook\$archFolder"
    New-Item -ItemType Directory -Force -Path $destDir | Out-Null

    $dllName = if ($archFolder -eq "x64") { "lunahook_rs64.dll" } else { "lunahook_rs32.dll" }
    Copy-Item -Force $lunahookDll (Join-Path $destDir $dllName)
    Write-Host "복사됨: $($lunahookDll) -> $(Join-Path $destDir $dllName)"

    if ($archFolder -eq "x86") {
        Write-Host "=== [$Triple] anemone_inject32 빌드 ==="
        $inject32Manifest = Join-Path $repoRoot "tools\inject32\Cargo.toml"
        cargo build --manifest-path $inject32Manifest --target $Triple --$Profile
        if ($LASTEXITCODE -ne 0) { throw "anemone_inject32 빌드 실패" }
        $helper = Join-Path $repoRoot "tools\inject32\target\$Triple\$Profile\anemone_inject32.exe"
        if (-not (Test-Path $helper)) {
            $helper = Join-Path $repoRoot "target\$Triple\$Profile\anemone_inject32.exe"
        }
        if (-not (Test-Path $helper)) {
            throw "anemone_inject32.exe 산출물을 찾지 못했습니다"
        }
        Copy-Item -Force $helper (Join-Path $destDir "anemone_inject32.exe")
        Write-Host "복사됨: $($helper) -> $(Join-Path $destDir 'anemone_inject32.exe')"
    }
}

$targets = @()
if ($TripleFilter -eq "" -or $TripleFilter -eq "x86_64") {
    $targets += "x86_64-pc-windows-msvc"
}
if ($TripleFilter -eq "" -or $TripleFilter -eq "i686") {
    $targets += "i686-pc-windows-msvc"
}

foreach ($triple in $targets) {
    Build-HookTargets -Triple $triple
}

Write-Host "`n후킹 바이너리 빌드 완료."
