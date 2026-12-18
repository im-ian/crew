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
# A runner has no explorer.exe; this shell stands in for it, so `crew stop` comes from a terminal.
$env:CREW_TRUSTED_SHELL = (Get-Process -Id $PID).Path
$marker = Join-Path $env:CREW_HOME 'crew.sock'

$failed = $false
# crew.exe runs as its own process, output to files, with a time limit: a daemon it starts can keep
# an inherited pipe open, and a pipe reader would then wait for it forever.
function Step($name, [string[]]$crewArgs, [scriptblock]$check = $null) {
    Write-Host "::group::$name"
    $out = Join-Path $env:CREW_HOME 'step.out'
    $err = Join-Path $env:CREW_HOME 'step.err'
    $p = Start-Process -FilePath $crew -ArgumentList $crewArgs -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    $done = $p.WaitForExit(90000)
    Get-Content $out, $err -ErrorAction SilentlyContinue | Write-Host
    if (-not $done) {
        Write-Host "FAILED: $name : no answer in 90 s"
        $script:failed = $true
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    } elseif ($p.ExitCode -ne 0) {
        Write-Host "FAILED: $name : exit code $($p.ExitCode)"
        $script:failed = $true
    } else {
        try { if ($check) { & $check }; Write-Host "ok: $name" }
        catch { Write-Host "FAILED: $name : $_"; $script:failed = $true }
    }
    Write-Host '::endgroup::'
}

# `crew remote list` starts the daemon when none runs, then asks it (`agent list` only reads the config).
Step 'start the daemon and ask it something' @('remote', 'list')
Step 'the daemon answers a second caller' @('remote', 'list')
Step 'the pipe marker is where the rest of Crew looks' @('remote', 'list') { if (-not (Test-Path $marker)) { throw 'crew.sock is missing' } }
$stopStart = Get-Date
Step 'stop the daemon (quickly, not by force)' @('stop') { if (((Get-Date) - $script:stopStart).TotalSeconds -gt 10) { throw 'stop took as long as a forced kill' } }

Write-Host '::group::the daemon is gone and its marker removed'
$deadline = (Get-Date).AddSeconds(20)
while ((Test-Path $marker) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
if (Test-Path $marker) { Write-Host 'FAILED: crew.sock is still there'; $failed = $true } else { Write-Host 'ok' }
Write-Host '::endgroup::'

Write-Host '::group::daemon log'
Get-ChildItem $env:CREW_HOME -Filter *.log -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "--- $($_.Name)"; Get-Content $_.FullName -Tail 80 }
Write-Host '::endgroup::'
Get-Process -Name crew -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
if ($failed) { exit 1 }
