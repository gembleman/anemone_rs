param(
    [switch]$Coverage
)

$ErrorActionPreference = 'Stop'

$previousEncoding = [Console]::OutputEncoding
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false

$repo = Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')
Push-Location -LiteralPath $repo

$failures = New-Object System.Collections.Generic.List[string]

function Invoke-Native {
    param([string]$Command, [string[]]$Arguments)

    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Command @Arguments 2>&1 | ForEach-Object { "$_" }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Test-Metric {
    param([string]$Name, [int]$Actual, [int]$Limit)

    $status = if ($Actual -le $Limit) { 'OK  ' } else { 'FAIL' }
    Write-Host ("[{0}] {1}: {2}건 (허용 {3}건)" -f $status, $Name, $Actual, $Limit)
    if ($Actual -gt $Limit) {
        $failures.Add(('{0}: {1} > {2}' -f $Name, $Actual, $Limit))
    }
}

try {
    Write-Host '== 빌드 · lint · 포맷 =='
    $clippy = Invoke-Native cargo @('clippy', '--all-targets', '--all-features', '--message-format=short')
    $clippyHits = @($clippy | Select-String -Pattern '\.rs:\d+.*(warning|error)').Count
    Test-Metric -Name 'clippy 경고/에러' -Actual $clippyHits -Limit 0

    Invoke-Native cargo @('fmt', '--check') | Out-Null
    Test-Metric -Name 'rustfmt 위반' -Actual ([int]($LASTEXITCODE -ne 0)) -Limit 0

    Write-Host ''
    Write-Host '== 유지보수성 =='
    $oversized = @(Get-ChildItem -Recurse -File -Include *.rs -Path src, tests |
            Where-Object { (Get-Content -LiteralPath $_.FullName).Count -gt 500 })
    foreach ($file in $oversized) {
        $count = (Get-Content -LiteralPath $file.FullName).Count
        Write-Host ("       초과: {0} ({1}줄)" -f (Resolve-Path -Relative $file.FullName), $count)
    }
    Test-Metric -Name '파일 LOC > 500' -Actual $oversized.Count -Limit 0

    if (Get-Command lizard -ErrorAction SilentlyContinue) {
        $lizard = @(Invoke-Native lizard @('src', '-l', 'rust', '-C', '15'))
        $warningStart = ($lizard | Select-String -Pattern '!!!! Warnings' | Select-Object -First 1).LineNumber
        $ccnHits = @()
        if ($warningStart) {
            $ccnHits = @($lizard[$warningStart..($lizard.Count - 1)] | Select-String -Pattern '@\d+-\d+@')
        }
        foreach ($hit in $ccnHits) {
            Write-Host ("       초과: {0}" -f $hit.Line.Trim())
        }
        Test-Metric -Name '순환 복잡도 > 15' -Actual $ccnHits.Count -Limit 0
    } else {
        Write-Host '[SKIP] lizard 미설치 - 순환 복잡도 검사 생략 (pip install lizard)'
    }

    if ((Get-Command rust-code-analysis-cli -ErrorAction SilentlyContinue) -and
        (Get-Command python -ErrorAction SilentlyContinue)) {
        $out = Join-Path $repo 'target/rca'
        Remove-Item -Recurse -Force -LiteralPath $out -ErrorAction SilentlyContinue
        New-Item -ItemType Directory -Force -Path $out | Out-Null
        Invoke-Native rust-code-analysis-cli @('-m', '-p', 'src', '-O', 'json', '-o', $out) | Out-Null

        $helper = Join-Path $PSScriptRoot 'cognitive-complexity.py'
        $cognitive = @(Invoke-Native python @($helper, $out, '--limit', '20') |
                Where-Object { $_ -match '\S' })
        foreach ($hit in $cognitive) {
            Write-Host ("       초과: {0}" -f $hit)
        }
        Test-Metric -Name '인지 복잡도 > 20' -Actual $cognitive.Count -Limit 0
    } else {
        Write-Host '[SKIP] rust-code-analysis-cli 또는 python 미설치 - 인지 복잡도 검사 생략'
    }

    Write-Host ''
    Write-Host '== Rust 안전성 =='
    if (Get-Command python -ErrorAction SilentlyContinue) {
        $helper = Join-Path $PSScriptRoot 'panic-paths.py'
        $panics = @(Invoke-Native python @($helper, '--path', 'src') |
                Where-Object { $_ -match '\S' })
        foreach ($hit in $panics) {
            Write-Host ("       {0}" -f $hit)
        }
        Test-Metric -Name '프로덕션 패닉 경로' -Actual $panics.Count -Limit 0
    } else {
        Write-Host '[SKIP] python 미설치 - 패닉 경로 검사 생략'
    }

    Write-Host ''
    Write-Host '== 보안 =='
    if (Get-Command cargo-audit -ErrorAction SilentlyContinue) {
        Invoke-Native cargo @('audit') | Out-Null
        Test-Metric -Name 'cargo audit 취약점' -Actual ([int]($LASTEXITCODE -ne 0)) -Limit 0
    } else {
        Write-Host '[SKIP] cargo-audit 미설치 (cargo install cargo-audit)'
    }

    if (Get-Command cargo-machete -ErrorAction SilentlyContinue) {
        $machete = Invoke-Native cargo @('machete')
        $unused = [int](-not ($machete -match "didn't find any unused dependencies"))
        Test-Metric -Name '미사용 의존성' -Actual $unused -Limit 0
    } else {
        Write-Host '[SKIP] cargo-machete 미설치 (cargo install cargo-machete)'
    }

    if ($Coverage) {
        Write-Host ''
        Write-Host '== 테스트 커버리지 =='
        Invoke-Native cargo @('llvm-cov', '--no-report', '--workspace') | Out-Null
        $report = Invoke-Native cargo @('llvm-cov', 'report', '--summary-only')

        $pureLines = 0; $pureMissed = 0
        $winLines = 0; $winMissed = 0
        foreach ($line in $report) {
            if ($line -notmatch '^(\S+\.rs)\s+\d+\s+\d+\s+[\d.]+%\s+\d+\s+\d+\s+[\d.]+%\s+(\d+)\s+(\d+)\s+') { continue }
            $path = Join-Path 'src' ($Matches[1] -replace '\\', '/')
            $total = [int]$Matches[2]
            $missed = [int]$Matches[3]
            if (-not (Test-Path -LiteralPath $path)) { continue }

            if ((Get-Content -Raw -LiteralPath $path) -match 'use windows_sys::|use windows::|windows_sys::Win32|windows_core::') {
                $winLines += $total; $winMissed += $missed
            } else {
                $pureLines += $total; $pureMissed += $missed
            }
        }

        if ($pureLines -gt 0) {
            $percent = [math]::Round(($pureLines - $pureMissed) / $pureLines * 100, 2)
            $status = if ($percent -ge 80) { 'OK  ' } else { 'FAIL' }
            Write-Host ("[{0}] 순수 로직 (Win32 비의존): {1}% / {2}줄 (하한 80%)" -f $status, $percent, $pureLines)
            if ($percent -lt 80) {
                $failures.Add(('순수 로직 커버리지: {0}% < 80%' -f $percent))
            }
        }
        if ($winLines -gt 0) {
            $percent = [math]::Round(($winLines - $winMissed) / $winLines * 100, 2)
            Write-Host ("[INFO] Win32/COM 직접 호출: {0}% / {1}줄 - 기준 없음, Win32 스모크 테스트 담당" -f $percent, $winLines)
        }
    }

    Write-Host ''
    if ($failures.Count -gt 0) {
        Write-Host ("품질 기준 미달 {0}건:" -f $failures.Count)
        foreach ($failure in $failures) { Write-Host ("  - {0}" -f $failure) }
        exit 1
    }
    Write-Host '모든 품질 기준을 충족합니다.'
} finally {
    Pop-Location
    [Console]::OutputEncoding = $previousEncoding
}
