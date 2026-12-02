<#
  Benchmark summary of one run's log (VICTORY_LOG_FILE with
  VICTORY_LOG=warn,victory_gpu::host=info): median FPS, frame time, CPU
  preparation by stage, GPU wait and memory, over a fixed window so runs of the
  same scene compare fairly.

  The window: from -Skip seconds after the first in-world second (more than
  -MinDraws draws a frame and no pipelines left compiling) for -Seconds
  seconds. Results go to the console and are appended to bench-history.csv
  beside the log, with -Label (default: the log's name) and the run's switches.

  powershell -File launcher\bench-summary.ps1 -Log C:\Games\victory-logs\run8.log [-Label "spare floor"] [-Skip 30] [-Seconds 120]
#>
param(
  [Parameter(Mandatory)] [string]$Log,
  [string]$Label,
  [int]$Skip = 30,
  [int]$Seconds = 120,
  [int]$MinDraws = 1000,
  [string]$Switches = ''
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $Log)) { Write-Output "bench: no log at $Log"; return }
if (-not $Label) { $Label = [IO.Path]::GetFileNameWithoutExtension($Log) }

$lines = Get-Content -LiteralPath $Log
# Several launches can append to one log: only the last one counts (each
# launch says its host float forms once, as the device is made).
$starts = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match 'host float forms for NVIDIA|card memory budget capped') { $i } })
if ($starts.Count) { $lines = $lines[$starts[-1]..($lines.Count - 1)] }
$rows = New-Object System.Collections.Generic.List[object]
$stage = $null
$vram = $null
foreach ($l in $lines) {
  if ($l -match 'by stage, the submitting thread: ([\d.]+) ms finding.*?, ([\d.]+) putting.*?, ([\d.]+) the lists.*?, ([\d.]+) snapshots, ([\d.]+) copies in the.*?, ([\d.]+) waiting') {
    $stage = @([double]$matches[1], [double]$matches[3], [double]$matches[5])
  } elseif ($l -match 'vram breakdown.*?vram_mb=(\d+).*?shared_mb=(\d+)') {
    $vram = @([int]$matches[1], [int]$matches[2])
  } elseif ($l -match '^(\S+)\s+INFO victory_gpu::host: ([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing: copies ([\d.]+) ms ([\d.]+) MB.*?; ([\d.]+) on the GPU; ([\d.]+) copying back.*?\), (\d+) draws.*?dropped (\d+) without a host pipeline \((\d+) being made\)') {
    $rows.Add([pscustomobject]@{
      t = [datetime]::Parse($matches[1]).ToUniversalTime()
      fps = [double]$matches[2]; ms = [double]$matches[3]; prep = [double]$matches[4]
      copyms = [double]$matches[5]; copymb = [double]$matches[6]; gpu = [double]$matches[7]; back = [double]$matches[8]
      draws = [int]$matches[9]; dropped = [int]$matches[10]; making = [int]$matches[11]
      ask = if ($stage) { $stage[0] } else { $null }; lists = if ($stage) { $stage[1] } else { $null }; card = if ($stage) { $stage[2] } else { $null }
      vram = if ($vram) { $vram[0] } else { $null }; shared = if ($vram) { $vram[1] } else { $null }
    })
  }
}
$first = $rows | Where-Object { $_.draws -gt $MinDraws -and $_.making -lt 30 } | Select-Object -First 1
if (-not $first) { Write-Output "bench: $Label - no in-world seconds in the log"; return }
$from = $first.t.AddSeconds($Skip); $to = $from.AddSeconds($Seconds)
$w = @($rows | Where-Object { $_.t -ge $from -and $_.t -lt $to -and $_.draws -gt $MinDraws })
if ($w.Count -lt 10) { $w = @($rows | Where-Object { $_.t -ge $first.t -and $_.draws -gt $MinDraws }); $note = 'short run: all in-world seconds used' } else { $note = '' }

function Q($vals, [double]$q) { $v = @($vals | Where-Object { $_ -ne $null } | Sort-Object); if (-not $v.Count) { return $null }; [math]::Round([double]$v[[int][Math]::Min($v.Count - 1, [Math]::Floor($v.Count * $q))], 1) }
$r = [ordered]@{
  when = (Get-Date -Format 'yyyy-MM-dd HH:mm'); label = $Label; seconds = $w.Count
  fps_median = Q ($w | ForEach-Object fps) 0.5; fps_p10 = Q ($w | ForEach-Object fps) 0.1; fps_p90 = Q ($w | ForEach-Object fps) 0.9
  ms_median = Q ($w | ForEach-Object ms) 0.5
  prep_ms = Q ($w | ForEach-Object prep) 0.5; ask_ms = Q ($w | ForEach-Object ask) 0.5; lists_ms = Q ($w | ForEach-Object lists) 0.5; card_ms = Q ($w | ForEach-Object card) 0.5
  copy_mb = Q ($w | ForEach-Object copymb) 0.5; gpu_ms = Q ($w | ForEach-Object gpu) 0.5; back_ms = Q ($w | ForEach-Object back) 0.5
  draws = Q ($w | ForEach-Object draws) 0.5; dropped = Q ($w | ForEach-Object dropped) 0.5
  vram_mb = Q ($w | ForEach-Object vram) 0.5; shared_mb = Q ($w | ForEach-Object shared) 0.5
  slow_seconds = @($w | Where-Object fps -lt 3).Count
  switches = $Switches; note = $note
}
Write-Output ''
Write-Output ("=== benchmark: {0} ({1} log lines from {2}s after the world loaded) ===" -f $Label, $r.seconds, $Skip)
Write-Output ("FPS median {0}  (worst 10%: {1}, best 10%: {2})   frame {3} ms   seconds under 3 FPS: {4}" -f $r.fps_median, $r.fps_p10, $r.fps_p90, $r.ms_median, $r.slow_seconds)
Write-Output ("CPU preparing {0} ms (asking {1}, lists' steps {2}, card copies {3})   copied {4} MB/frame" -f $r.prep_ms, $r.ask_ms, $r.lists_ms, $r.card_ms, $r.copy_mb)
Write-Output ("GPU {0} ms   copy-back {1} ms   draws {2} (dropped {3})   VRAM {4} MB, shared {5} MB" -f $r.gpu_ms, $r.back_ms, $r.draws, $r.dropped, $r.vram_mb, $r.shared_mb)
# The steady score: the last 90 seconds, by time. (The log has a line about
# every 5 s: "seconds" above are lines, and that window starts in the opening
# scenes. Normal runs of one build agree within ~0.3 FPS on this score.)
$endT = $rows[$rows.Count - 1].t; $fr = 0.0; $sec = 0.0
for ($i = 1; $i -lt $rows.Count; $i++) {
  if ($rows[$i].t -gt $endT.AddSeconds(-90) -and $rows[$i].draws -gt $MinDraws) { $d = ($rows[$i].t - $rows[$i - 1].t).TotalSeconds; $sec += $d; $fr += $d * $rows[$i].fps }
}
$steady = if ($sec -ge 45) { [math]::Round($fr / $sec, 1) } else { $null }
$len = [int]($endT - $rows[0].t).TotalSeconds
if ($null -ne $steady) { Write-Output ("STEADY {0} FPS over the last {1:N0} s (compare only runs of about the same length: this one {2} s)" -f $steady, $sec, $len) }
else { Write-Output 'STEADY: not enough play at the end of this run to score' }
[pscustomobject][ordered]@{ when = $r.when; label = $Label; steady_fps = $steady; length_s = $len; switches = $Switches } |
  Export-Csv -LiteralPath (Join-Path (Split-Path -Parent $Log) 'bench-steady.csv') -Append -NoTypeInformation -Encoding UTF8
if ($note) { Write-Output "note: $note" }
$csv = Join-Path (Split-Path -Parent $Log) 'bench-history.csv'
[pscustomobject]$r | Export-Csv -LiteralPath $csv -Append -NoTypeInformation -Encoding UTF8
Write-Output "appended to $csv"
