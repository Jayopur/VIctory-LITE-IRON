<#
Unattended benchmark: runs the game with the launcher's saved settings plus
changes, for a fixed time, closes it, and prints and records the summary
(bench-summary.ps1, appended to bench-history.csv).

  auto-bench.ps1 -Label name [-Seconds 180] [-Set 'K=V;K=V'] [-Unset 'K;K']
                 [-Skip 30] [-Window 120]

Settings come from %LOCALAPPDATA%\VIctory\launcher.json (game exe, console,
overrides); nothing there is changed. The log is
C:\Games\victory-logs\auto-<label>.log.
#>
param(
  [Parameter(Mandatory)] [string]$Label,
  [int]$Seconds = 180,
  [string]$Set = '',
  [string]$Unset = '',
  [int]$Skip = 30,
  [int]$Window = 120,
  [switch]$Profile,
  # Another profile script and console than the launcher's (e.g. -PlayScript Play-VIctory.cmd -Console series-x).
  [string]$PlayScript = '',
  [string]$Console = ''
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$settings = Get-Content -Raw (Join-Path $env:LOCALAPPDATA 'VIctory\launcher.json') | ConvertFrom-Json
$env_ = [ordered]@{}
foreach ($p in $settings.overrides.PSObject.Properties) { $env_[$p.Name] = [string]$p.Value }
foreach ($k in ($Unset -split ';' | Where-Object { $_ })) { $env_.Remove($k.Trim()) }
foreach ($kv in ($Set -split ';' | Where-Object { $_ })) {
  $k, $v = $kv -split '=', 2
  $env_[$k.Trim()] = $v.Trim()
}
# C:\Games\victory-logs where it exists (the test laptop), else logs\ beside the launcher folder.
$logDir = if (Test-Path -LiteralPath 'C:\Games\victory-logs') { 'C:\Games\victory-logs' } else { Join-Path $repo 'logs' }
if (-not (Test-Path -LiteralPath $logDir)) { New-Item -ItemType Directory -Force -Path $logDir | Out-Null }
$log = Join-Path $logDir "auto-$Label.log"
if (Test-Path $log) { Remove-Item $log }
$env_['VICTORY_LOG_FILE'] = $log
# Past the start screens: Enter (the A button) every 4 s from 10 s to 150 s, unless set.
if (-not $env_.Contains('VICTORY_KEYS')) { $env_['VICTORY_KEYS'] = ((10..37 | ForEach-Object { "{0}:Enter" -f ($_ * 4) }) -join ',') }
if (-not $env_.Contains('VICTORY_LOG')) { $env_['VICTORY_LOG'] = 'warn,victory_gpu::host=info' }

# The launcher's profile script and its argument ("... (Play-4GB-VRAM.cmd 8gb)"); the 4 GB one if none is named.
$play, $playArg = 'Play-4GB-VRAM.cmd', ''
if ([string]$settings.profile -match '\((Play-[\w-]+\.cmd)(?: (\w+))?\)') { $play = $Matches[1]; if ($Matches[2]) { $playArg = $Matches[2] } }
if ($PlayScript) { $play, $playArg = $PlayScript, '' }
$psi = New-Object Diagnostics.ProcessStartInfo $env:ComSpec, ('/c ""{0}" {1} >nul 2>&1"' -f (Join-Path $repo $play), $playArg)
$psi.WorkingDirectory = $repo
$psi.UseShellExecute = $false
foreach ($k in $env_.Keys) { $psi.EnvironmentVariables[$k] = $env_[$k] }
$psi.EnvironmentVariables['VICTORY_GAME_EXE'] = $settings.gameExe
$psi.EnvironmentVariables['VICTORY_CONSOLE_MODEL'] = if ($Console) { $Console } else { $settings.console }
# The card should be idle before a run: anything else on it skews the numbers
# (a hidden miner held 2.3 GB of it once).
# (NVIDIA only: nvidia-smi. On AMD and Intel cards it is not there, and with
# ErrorActionPreference Stop calling it ended the benchmark at once.)
if (Get-Command nvidia-smi -ErrorAction SilentlyContinue) {
  try {
    $used = @(& nvidia-smi --query-gpu=memory.used,utilization.gpu --format=csv,noheader,nounits 2>$null)
    if ($used.Count -gt 0 -and $used[0]) {
      $mb, $util = ($used[0] -split ',') | ForEach-Object { [int]$_.Trim() }
      Write-Output ("[auto-bench] card before the run: {0} MB used, {1}% busy" -f $mb, $util)
      if ($mb -gt 300 -or $util -gt 10) { Write-Output '[auto-bench] WARNING: something else is using the card' }
    }
  } catch { Write-Output "[auto-bench] (could not read the card's use: $($_.Exception.Message))" }
}
# Other programs heavy on CPU right now, for the record.
Get-Process | Where-Object { $_.CPU -and $_.ProcessName -notmatch '^(Idle|System)$' } | Sort-Object CPU -Descending | Select-Object -First 5 |
  ForEach-Object { Write-Output ("[auto-bench]   busy: {0} ({1:N0} s CPU, {2} MB)" -f $_.ProcessName, $_.CPU, [int]($_.WorkingSet64 / 1MB)) }
$started = Get-Date
$shell = [Diagnostics.Process]::Start($psi)
Write-Output ("[auto-bench] {0}: running {1} s" -f $Label, $Seconds)
$profiled = $false
while (((Get-Date) - $started).TotalSeconds -lt $Seconds -and -not $shell.HasExited) {
  Start-Sleep -Seconds 5
  # With -Profile: the sampling profiler for 20 s, 40 s before the end (in the world by then).
  if ($Profile -and -not $profiled -and ((Get-Date) - $started).TotalSeconds -ge $Seconds - 40) {
    $profiled = $true
    $game = Get-CimInstance Win32_Process -Filter "Name='victory.exe'" | Where-Object { $_.CreationDate -ge $started.AddSeconds(-2) } | Select-Object -First 1
    if ($game) {
      $out = Join-Path $logDir "auto-$Label-profile.txt"
      try {
        Start-Process -FilePath (Join-Path $repo 'target\release\victory-profile.exe') -ArgumentList '--pid', $game.ProcessId, '--seconds', '20', '--symbols', "`"$(Join-Path $repo 'target\release')`"", '--out', "`"$out`"" `
          -Wait -NoNewWindow -RedirectStandardError (Join-Path $logDir "auto-$Label-profile.err")
      } catch { Write-Output "[auto-bench] profiler failed: $($_.Exception.Message)" }
      Write-Output "[auto-bench] profile: $out"
    }
  }
}
$exitedEarly = $shell.HasExited
# Close the game: victory.exe processes started after this run began.
Get-CimInstance Win32_Process -Filter "Name='victory.exe'" |
  Where-Object { $_.CreationDate -ge $started.AddSeconds(-2) } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
if (-not $shell.HasExited) { Stop-Process -Id $shell.Id -Force -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 2
if ($exitedEarly) { Write-Output "[auto-bench] the game exited before the time was up (crash or error): see $log" }
$switches = (($env_.Keys | Where-Object { $_ -notmatch '^VICTORY_LOG' } | Sort-Object | ForEach-Object { '{0}={1}' -f $_, $env_[$_] }) -join ' ')
& (Join-Path $PSScriptRoot 'bench-summary.ps1') -Log $log -Label $Label -Skip $Skip -Seconds $Window -Switches $switches
