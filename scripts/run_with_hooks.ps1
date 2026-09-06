param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$Executable,

    [Parameter(Position = 1, ValueFromRemainingArguments = $true)]
    [string[]]$ExecutableArgs
)

$ErrorActionPreference = "Stop"

if ([System.IO.Path]::GetFileName($Executable) -ne "anemone_rs.exe") {
    & $Executable @ExecutableArgs
    exit $LASTEXITCODE
}

$profile = $null
$path = Split-Path -Parent $Executable
while ($path) {
    $leaf = Split-Path -Leaf $path
    if ($leaf -eq "release" -or $leaf -eq "debug") {
        $profile = $leaf
        break
    }
    $parent = Split-Path -Parent $path
    if ($parent -eq $path) {
        break
    }
    $path = $parent
}

if (-not $profile) {
    throw "실행 파일 경로에서 Cargo 프로필을 확인할 수 없습니다: $Executable"
}

& (Join-Path $PSScriptRoot "build_hooks.ps1") -Profile $profile
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

& $Executable @ExecutableArgs
exit $LASTEXITCODE
