param(
    [Parameter(Position = 0)]
    [string]$Executable,

    [Parameter(Position = 1, ValueFromRemainingArguments = $true)]
    [string[]]$ExecutableArgs,

    [ValidateSet("release", "debug")]
    [string]$Profile,

    [switch]$BuildOnly
)

$ErrorActionPreference = "Stop"

if ($BuildOnly) {
    if (-not $Profile) {
        throw "BuildOnly에는 Profile이 필요합니다."
    }

    & (Join-Path $PSScriptRoot "build_hooks.ps1") -Profile $Profile
    exit $LASTEXITCODE
}

if (-not $Executable) {
    throw "실행 파일 경로가 필요합니다."
}

if ([System.IO.Path]::GetFileName($Executable) -ne "anemone_rs.exe") {
    & $Executable @ExecutableArgs
    exit $LASTEXITCODE
}

$resolvedProfile = $null
$path = Split-Path -Parent $Executable
while ($path) {
    $leaf = Split-Path -Leaf $path
    if ($leaf -eq "release" -or $leaf -eq "debug") {
        $resolvedProfile = $leaf
        break
    }
    $parent = Split-Path -Parent $path
    if ($parent -eq $path) {
        break
    }
    $path = $parent
}

if (-not $resolvedProfile) {
    throw "실행 파일 경로에서 Cargo 프로필을 확인할 수 없습니다: $Executable"
}

& (Join-Path $PSScriptRoot "build_hooks.ps1") -Profile $resolvedProfile
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

& $Executable @ExecutableArgs
exit $LASTEXITCODE
