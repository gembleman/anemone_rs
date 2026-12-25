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

    $cargoProfileArgs = @()
    if ($Profile -eq "release") {
        $cargoProfileArgs += "--release"
    }

    $lunahookLtoArgs = @()
    if ($Profile -eq "release" -and $env:ANEMONE_GITHUB_RELEASE -eq "1") {
        $lunahookLtoArgs = @("--config", "profile.release.lto='thin'", "--config", "profile.release.codegen-units=1")
    }

    Write-Host "=== [$Triple] lunahook_rs (cdylib) 빌드 ==="
    Push-Location $lunahookDir
    try {
        cargo build --target $Triple @cargoProfileArgs @lunahookLtoArgs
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
    $dllDestination = Join-Path $destDir $dllName
    $needsCopy = -not (Test-Path -LiteralPath $dllDestination)
    if (-not $needsCopy) {
        $sourceHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $lunahookDll).Hash
        $destinationHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $dllDestination).Hash
        $needsCopy = $sourceHash -ne $destinationHash
    }
    if ($needsCopy) {
        try {
            Copy-Item -LiteralPath $lunahookDll -Destination $dllDestination -Force
        } catch {
            throw "후킹 DLL을 교체할 수 없습니다: $dllDestination`n이 DLL을 사용 중인 게임을 완전히 종료한 뒤 다시 실행해 주세요.`n$($_.Exception.Message)"
        }
        Write-Host "복사됨: $($lunahookDll) -> $dllDestination"
    } else {
        Write-Host "최신 상태: $dllDestination"
    }

    if ($archFolder -eq "x86") {
        Write-Host "=== [$Triple] anemone_inject32 빌드 ==="
        $inject32Manifest = Join-Path $repoRoot "tools\inject32\Cargo.toml"
        cargo build --manifest-path $inject32Manifest --target $Triple @cargoProfileArgs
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

$hookRoot = Join-Path $repoRoot "target\x86_64-pc-windows-msvc\$Profile\hook"
if ($TripleFilter -eq "") {
    $checksums = foreach ($name in "x64/lunahook_rs64.dll", "x86/lunahook_rs32.dll", "x86/anemone_inject32.exe") {
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $hookRoot $name)).Hash.ToLowerInvariant()
        "$hash  $name"
    }
    [System.IO.File]::WriteAllLines((Join-Path $hookRoot "SHA256SUMS"), [string[]]$checksums)
}

Write-Host "`n후킹 바이너리 빌드 완료."
