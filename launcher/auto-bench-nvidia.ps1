<#
Unattended benchmark of a VIctory-NVIDIA build (built from source in
C:\Games\VIctory-NVIDIA), driven like auto-bench.ps1: the same game, a fixed
time, Enter pressed into the world, then closed. Its data stays in
C:\Games\nvidia-home (VICTORY_HOME), apart from this fork's.

  auto-bench-nvidia.ps1 -Label name [-Seconds 420] [-Set 'K=V;K=V'] [-PlayArgs '...']
#>
param(
  [Parameter(Mandatory)] [string]$Label,
  [int]$Seconds = 420,
  [string]$Set = '',
  [string]$PlayArgs = '--series-s --dlss off --fps 1000',
  # A file to append live keys to (VICTORY_KEYS_FILE); with it no scripted Enter presses.
  [string]$KeysFile = ''
)
$ErrorActionPreference = 'Stop'
$exe = 'C:\Games\VIctory-NVIDIA\target\release\victory.exe'
$settings = Get-Content -Raw (Join-Path $env:LOCALAPPDATA 'VIctory\launcher.json') | ConvertFrom-Json
$log = "C:\Games\victory-logs\auto-$Label.log"
if (Test-Path $log) { Remove-Item $log }
# Upstream's A button is Space (Enter is not A there).
$keys = (10..60 | ForEach-Object { "{0}:Space" -f ($_ * 4) }) -join ','
$sets = $(if ($KeysFile) { @("VICTORY_KEYS_FILE=$KeysFile") } else { @("VICTORY_KEYS=$keys") }) + ($Set -split ';' | Where-Object { $_ })
$argList = @('play', "`"$($settings.gameExe)`"") + ($PlayArgs -split ' ' | Where-Object { $_ }) + ($sets | ForEach-Object { '--set'; $_ })

$used = & nvidia-smi --query-gpu=memory.used,utilization.gpu --format=csv,noheader,nounits 2>$null
if ($used) { Write-Output "[auto-bench-nvidia] card before the run: $used (MB used, % busy)" }

$psi = New-Object Diagnostics.ProcessStartInfo $exe, ($argList -join ' ')
$psi.WorkingDirectory = 'C:\Games\VIctory-NVIDIA'
$psi.UseShellExecute = $false
# Not a terminal: play asks nothing (no download prompts).
$psi.RedirectStandardInput = $true
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.EnvironmentVariables['VICTORY_HOME'] = 'C:\Games\nvidia-home'
$psi.EnvironmentVariables['VICTORY_LOG_FILE'] = $log
$psi.EnvironmentVariables['VICTORY_LOG'] = 'warn,victory_gpu::host=info'
$started = Get-Date
$p = [Diagnostics.Process]::Start($psi)
$p.StandardInput.Close()
# Drain output so the pipes never fill.
$null = $p.StandardOutput.ReadToEndAsync()
$null = $p.StandardError.ReadToEndAsync()
Write-Output "[auto-bench-nvidia] ${Label}: running $Seconds s: $($argList -join ' ')"
while (((Get-Date) - $started).TotalSeconds -lt $Seconds -and -not $p.HasExited) { Start-Sleep -Seconds 5 }
$early = $p.HasExited
Get-CimInstance Win32_Process -Filter "Name='victory.exe'" | Where-Object { $_.CreationDate -ge $started.AddSeconds(-2) } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
if ($early) { Write-Output "[auto-bench-nvidia] the game exited early (code $($p.ExitCode)): see $log" }
Write-Output "[auto-bench-nvidia] log: $log"
# The run's log: play keeps its own under VICTORY_HOME\logs.
$log = (Get-ChildItem 'C:\Games\nvidia-home\logs\*.log' | Where-Object LastWriteTime -ge $started | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
Write-Output "[auto-bench-nvidia] play log: $log"
$rows = foreach ($l in (Select-String -Path $log -Pattern ' fps, ').Line) {
  if ($l -match '([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing.*?; ([\d.]+) on the GPU; ([\d.]+) copying back.*?\), (\d+) draws/frame') {
    [pscustomobject]@{ fps = [double]$matches[1]; ms = [double]$matches[2]; prep = [double]$matches[3]; gpu = [double]$matches[4]; back = [double]$matches[5]; draws = [int]$matches[6] }
  }
}
$world = @($rows | Where-Object draws -ge 1000)
if (-not $world.Count) { Write-Output "[auto-bench-nvidia] no in-world seconds (1000+ draws)"; return }
function Med($v) { $s = @($v | Sort-Object); $s[[int][math]::Floor(($s.Count - 1) / 2)] }
Write-Output ("=== {0}: {1} in-world seconds: FPS median {2}, frame {3} ms, preparing {4} ms, GPU {5} ms, copy-back {6} ms, draws {7}" -f $Label, $world.Count,
  (Med ($world | ForEach-Object fps)), (Med ($world | ForEach-Object ms)), (Med ($world | ForEach-Object prep)), (Med ($world | ForEach-Object gpu)), (Med ($world | ForEach-Object back)), (Med ($world | ForEach-Object draws)))
