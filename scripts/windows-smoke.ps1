# Windows 러너에서 데몬을 실제로 띄워 crew 명령 몇 개를 돌린다.
#   pwsh scripts/windows-smoke.ps1 [path\to\crew.exe]
# CREW_HOME 을 임시 폴더로 격리하므로 실제 사용자 데이터를 건드리지 않는다.
# 끝나면 데몬 로그를 출력한다(실패 원인이 거기 있다).
$ErrorActionPreference = 'Stop'
$crew = if ($args.Count -gt 0) { $args[0] } else { 'target\debug\crew.exe' }
$crew = (Resolve-Path $crew).Path
$env:CREW_HOME = Join-Path ([System.IO.Path]::GetTempPath()) ("crew-smoke-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $env:CREW_HOME | Out-Null
Write-Host "CREW_HOME=$env:CREW_HOME"

$failed = $false
function Step($name, [scriptblock]$body) {
    Write-Host "::group::$name"
    try {
        $out = & $body 2>&1 | Out-String
        Write-Host $out
        if ($LASTEXITCODE -ne 0) { throw "exit code $LASTEXITCODE" }
        Write-Host "ok: $name"
    } catch {
        Write-Host "FAILED: $name : $_"
        $script:failed = $true
    }
    Write-Host "::endgroup::"
}

# `crew remote list` starts the daemon when none runs, then asks it (`agent list` only reads the config).
Step 'start the daemon and ask it something' { & $crew remote list }
Step 'the daemon answers a second caller' { & $crew remote list }
Step 'the pipe marker is where the rest of Crew looks' {
    if (-not (Test-Path (Join-Path $env:CREW_HOME 'crew.sock'))) { throw 'crew.sock is missing' }
    $global:LASTEXITCODE = 0
}
Step 'stop the daemon' { & $crew stop }
Step 'the daemon is gone and its marker removed' {
    $deadline = (Get-Date).AddSeconds(20)
    while ((Test-Path (Join-Path $env:CREW_HOME 'crew.sock')) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
    if (Test-Path (Join-Path $env:CREW_HOME 'crew.sock')) { throw 'crew.sock is still there' }
    $global:LASTEXITCODE = 0
}

Write-Host '::group::daemon log'
Get-ChildItem $env:CREW_HOME -Filter *.log -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "--- $($_.Name)"; Get-Content $_.FullName -Tail 80 }
Write-Host '::endgroup::'
Get-Process -Name crew -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
if ($failed) { exit 1 }
