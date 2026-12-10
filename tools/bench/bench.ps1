# Repeatable benchmark: starts the game through launch.ps1 (-Ports switches), presses A through the
# menus once the pipelines are made, teleports the player to one fixed spot with a fixed clock and
# weather (LARP_BENCH_*), records PresentMon for a fixed window (standing, then walking straight on),
# closes the game, and repeats. Results: logs\bench\<label>\ (CSV per run, summary.txt).
#
#   bench.ps1 -Exe larp-bench.exe -Label baseline [-Runs 3] [-Set LARP_X=1,LARP_Y=0] [-CardTimes]
param(
    [string]$Exe = 'larp-bench.exe',
    [string]$Label = 'run',
    [int]$Runs = 3,
    [string]$At = '',          # x,y,z[,heading]; empty with -Where: only find where the save starts
    [string]$Clock = '12:00',
    [string]$Weather = 'extrasunny',
    [int]$Settle = 10,        # seconds after the spot is taken before recording
    [int]$Walk = 15,          # seconds recorded walking forward, camera as the teleport left it (0: none)
    [int]$Spin = 20,          # then seconds recorded standing, the camera turning right (0: none)
    [double]$SpinRate = 0.5,  # right stick x while spinning (0..1)
    [int]$FrameRate = 1000,   # cap for the run (1000 = uncapped); frame generation off
    [string[]]$Set = @(),     # extra KEY=VALUE switches for this label (A/B)
    [switch]$CardTimes,
    [switch]$Where,           # log the player's place every 5 s (to pick a spot)
    [int]$MenuPresses = 12,
    [string]$Save = 'saves.bench-spot-20261210',  # copy of data\7952987A\saves put back before each run and at the end ('' : none)
    [int]$TimeoutS = 900
)
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
$here = Split-Path -Parent $bin
$pm = if ($env:PRESENTMON) { $env:PRESENTMON } else { Join-Path $env:USERPROFILE 'Tools\PresentMon\PresentMon-2.6.1-x64.exe' }
$out = Join-Path $here "logs\bench\$Label"
New-Item -ItemType Directory -Force $out | Out-Null

if (Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($Exe)) -ErrorAction SilentlyContinue) { throw "$Exe is already running" }

# Input: A presses through the title screen and menus after the pipeline hold, then a walk.
$script = Join-Path $out 'input.txt'
$lines = @('# bench.ps1')
for ($i = 0; $i -lt $MenuPresses; $i++) { $lines += "h$(4 + 4 * $i) press A 150" }
if ($Walk -gt 0) {
    $lines += "b$Settle stick l 0 1"
    $lines += "b$($Settle + $Walk) stick l 0 0"
}
# Screenshots before the recorded window, with the world's time stopped (LARP_BENCH_FREEZE 1..8 s after
# the spot: traffic and pedestrians still), so that two runs show the same scene; the camera has not
# moved yet. Where the walk and the spin end differs run to run, so no shots there.
$shotAt = @(5, 6, 7)
foreach ($t in $shotAt) { $lines += "b$t shot" }
if ($Spin -gt 0) {
    $lines += "b$($Settle + $Walk) stick r $SpinRate 0"
    $lines += "b$($Settle + $Walk + $Spin) stick r 0 0"
}
Set-Content -LiteralPath $script -Value $lines -Encoding ascii

$envLines = @(
    "LARP_INPUT_SCRIPT=$script",
    "LARP_BENCH_CLOCK=$Clock",
    "LARP_BENCH_WEATHER=$Weather",
    "LARP_FRAME_RATE=$FrameRate",
    'LARP_FRAME_GENERATION=off',
    'LARP_BENCH_FREEZE=1,8'
)
if ($At) { $envLines += "LARP_BENCH_AT=$At" } elseif (-not $Where) { throw '-At x,y,z[,heading] (or -Where to find a spot)' }
if ($CardTimes) { $envLines += 'LARP_CARD_TIMES=1' }
if ($Where) { $envLines += 'LARP_WHERE=1' }
$envLines += $Set
$envFile = Join-Path $out 'env.txt'
Set-Content -LiteralPath $envFile -Value $envLines -Encoding ascii

$record = $Walk + $Spin
$name = [IO.Path]::GetFileNameWithoutExtension($Exe)
function Stop-Game($launcher) {
    Get-Process -Name $name -ErrorAction SilentlyContinue | ForEach-Object { $null = $_.CloseMainWindow() }
    if (-not $launcher.WaitForExit(30000)) {
        Get-Process -Name $name -ErrorAction SilentlyContinue | Stop-Process -Force
        $null = $launcher.WaitForExit(30000)
    }
    Start-Sleep -Seconds 5
}
# The same save at every start: the snapshot taken at the spot, so autosaves made in a run
# never move the next run's start.
$saves = Join-Path $here 'data\7952987A\saves'
function Restore-Save {
    if (-not $Save) { return }
    $snap = Join-Path $here "data\7952987A\$Save"
    if (-not (Test-Path -LiteralPath $snap)) { throw "no save snapshot $snap" }
    $null = robocopy $snap $saves /MIR /NJH /NJS /NFL /NDL /NP
    if ($LASTEXITCODE -ge 8) { throw "robocopy failed ($LASTEXITCODE) putting back $snap" }
}
# A crash (the game ends, or the GPU device is removed) before or during the recording throws the
# attempt away and starts the game again, up to $Tries times a run.
$Tries = 4
$pattern = if ($At) { 'bench: spot taken' } else { 'where: ' }
$crashes = 0
for ($r = 1; $r -le $Runs; $r++) {
    $ok = $false
    for ($try = 1; $try -le $Tries -and -not $ok; $try++) {
        $logName = "bench-$Label-$r.log"
        $log = Join-Path $here "logs\$logName"
        Remove-Item -LiteralPath $log, "$log.err" -ErrorAction SilentlyContinue
        $shots = Join-Path $out "shots-run$r"
        Remove-Item -Recurse -Force -LiteralPath $shots -ErrorAction SilentlyContinue
        Set-Content -LiteralPath $envFile -Value ($envLines + "LARP_SCREENSHOT_DIR=$shots") -Encoding ascii
        Restore-Save
        Write-Host "[$Label $r/$Runs] starting (try $try/$Tries)"
        $launcher = Start-Process powershell -PassThru -WindowStyle Minimized -ArgumentList @(
            '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$(Join-Path $bin 'launch.ps1')`"",
            '-Ports', '-Exe', $Exe, '-EnvFile', "`"$envFile`"", '-LogName', $logName)
        $t0 = Get-Date
        $taken = $null
        $why = $null
        while (-not $taken -and -not $why) {
            Start-Sleep -Seconds 2
            if ($launcher.HasExited) { $why = 'the game ended before the spot was taken' }
            elseif (((Get-Date) - $t0).TotalSeconds -gt $TimeoutS) { $why = "no '$pattern' in $TimeoutS s" }
            else {
                $logs_ = @($log, "$log.err") | Where-Object { Test-Path $_ }
                if ($logs_ -and (Select-String -LiteralPath $logs_ -Pattern 'host GPU failure|device removed' -Quiet)) { $why = 'GPU device removed' }
                elseif ($logs_) { $taken = Select-String -LiteralPath $logs_ -Pattern $pattern -SimpleMatch | Select-Object -Skip $(if ($At) { 0 } else { 6 }) -First 1 }
            }
        }
        if ($why) {
            $crashes++
            Write-Host "[$Label $r/$Runs] try $try failed: $why" -ForegroundColor Yellow
            if (Test-Path $log) { Copy-Item -LiteralPath $log -Destination (Join-Path $out "run$r-failed$try.log") }
            if (Test-Path "$log.err") { Copy-Item -LiteralPath "$log.err" -Destination (Join-Path $out "run$r-failed$try.err.log") }
            Stop-Game $launcher
            continue
        }
        if (-not $At) {
            Select-String -LiteralPath @($log, "$log.err" | Where-Object { Test-Path $_ }) -Pattern 'where: ' -SimpleMatch | ForEach-Object { $_.Line.Trim() }
            Stop-Game $launcher
            Copy-Item -LiteralPath $log -Destination (Join-Path $out "run$r.log")
            Restore-Save
            exit 0
        }
        Write-Host "[$Label $r/$Runs] $($taken.Line.Trim())"
        $csv = Join-Path $out "run$r.csv"
        if (Test-Path $csv) { Remove-Item -LiteralPath $csv }
        # the shots after the recording: wait for them before closing the game
        $p = Start-Process $pm -PassThru -WindowStyle Hidden -ArgumentList @(
            '--process_name', $Exe, '--output_file', "`"$csv`"", '--delay', "$Settle", '--timed', "$record",
            '--terminate_after_timed', '--no_console_stats', '--stop_existing_session', '--session_name', 'larpbench')
        $p.WaitForExit()
        Start-Sleep -Seconds 2
        Copy-Item -LiteralPath $log -Destination (Join-Path $out "run$r.log")
        if (Test-Path "$log.err") { Copy-Item -LiteralPath "$log.err" -Destination (Join-Path $out "run$r.err.log") }
        $died = $launcher.HasExited -or (Select-String -LiteralPath @($log, "$log.err" | Where-Object { Test-Path $_ }) -Pattern 'host GPU failure|device removed' -Quiet)
        Stop-Game $launcher
        if ($died) {
            $crashes++
            Write-Host "[$Label $r/$Runs] try $try crashed during the recording; thrown away" -ForegroundColor Yellow
            Move-Item -Force -LiteralPath $csv -Destination (Join-Path $out "run$r-failed$try.csv") -ErrorAction SilentlyContinue
            Move-Item -Force -LiteralPath (Join-Path $out "run$r.log") -Destination (Join-Path $out "run$r-failed$try.log")
            continue
        }
        $ok = $true
    }
    if (-not $ok) { Write-Host "[$Label $r/$Runs] gave up after $Tries tries" -ForegroundColor Red }
}
Restore-Save
Write-Host "crashes thrown away: $crashes"
& python (Join-Path $bin 'bench-summary.py') $out $Walk $Spin | Tee-Object -FilePath (Join-Path $out 'summary.txt')
