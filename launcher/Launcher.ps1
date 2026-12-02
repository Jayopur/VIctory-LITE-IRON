<#
  VIctory LITE launcher: pick the title executable (or any PE file), the
  victory.exe build, a launch profile and per-variable overrides, then start
  it in a console window of its own.

  Settings (paths to YOUR files) are kept outside the repository, in
  %LOCALAPPDATA%\VIctory\launcher.json. Every launch also writes the exact
  script it ran to %LOCALAPPDATA%\VIctory\last-launch.cmd, so a run can be
  repeated or shared without the GUI.

  Its functions are used by Steel.ps1 (Steel.cmd), the one launcher.
  -DryRun prints the script for the saved settings instead of opening the window.
  -SettingsFile <path> uses another settings file (for testing).
  -Snapshot <file.png> renders the window to a PNG and closes it (for testing).
#>
param([switch]$DryRun, [string]$SettingsFile, [string]$Snapshot, [switch]$CoreOnly)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Repo     = Split-Path -Parent $PSScriptRoot
$DataDir  = Join-Path $env:LOCALAPPDATA 'VIctory'
$Settings = if ($SettingsFile) { $SettingsFile } else { Join-Path $DataDir 'launcher.json' }
$LastRun  = Join-Path $DataDir 'last-launch.cmd'
# A build from source (target\release), else the release zip's (victory.exe in the engine folder, beside launcher).
$DefaultRunner = Join-Path $Repo 'target\release\victory.exe'
if (-not (Test-Path -LiteralPath $DefaultRunner) -and (Test-Path -LiteralPath (Join-Path $Repo 'victory.exe'))) {
  $DefaultRunner = Join-Path $Repo 'victory.exe'
}
$DefaultCache  = Join-Path $DataDir 'cache-pareto'

# ---------------------------------------------------------------------------
# Profiles and actions
# ---------------------------------------------------------------------------

# Script: the launcher .cmd the profile runs (its VICTORY_* defaults are read
# from it). Arg: what is passed to it. Block: only the lines inside this
# "if ... (" block count first (the 8 GB variant), then the rest of the file.
$Profiles = [ordered]@{
  '4 GB VRAM / 16 GB RAM (Play-4GB-VRAM.cmd)' = @{ Script = 'Play-4GB-VRAM.cmd'; Arg = '';    Block = $null }
  '4 GB VRAM / 8 GB RAM (Play-4GB-VRAM.cmd 8gb)' = @{ Script = 'Play-4GB-VRAM.cmd'; Arg = '8gb'; Block = '"8gb"' }
  'Upstream high VRAM (Play-VIctory.cmd)'     = @{ Script = 'Play-VIctory.cmd';  Arg = '';    Block = $null }
  'None - only my overrides'                  = @{ Script = $null;               Arg = '';    Block = $null }
}

$Actions = @(
  'Run the game',
  'Precompile shaders (victory shaders <game folder>)',
  'Inspect executable (victory inspect --imports)',
  'Show resolved config (victory config)'
)

$Consoles = @('series-s', 'series-x')

# Variables the launcher itself sets from the fields above, not tuning knobs.
$Plumbing = @('VICTORY_GAME_EXE', 'VICTORY_GAME_DIR', 'VICTORY_RUNNER', 'VICTORY_CONSOLE_MODEL', 'VICTORY_RUN_ARGS')

# VICTORY_* defaults a profile script sets: name -> value, in file order.
function Get-ProfileDefaults([string]$profileName) {
  $p = $Profiles[$profileName]
  $result = [ordered]@{}
  if (-not $p.Script) { return $result }
  $path = Join-Path $Repo $p.Script
  if (-not (Test-Path $path)) { return $result }
  $lines = Get-Content -LiteralPath $path
  $rx = '^\s*if not defined (VICTORY_\w+)\s+(?:if not defined \w+\s+)?set "\1=(.*)"\s*$'
  # Lines inside "if ... (" blocks belong to that condition (the 8 GB variant):
  # only the profile's own block counts, first; every other line at the top level.
  $mine = @(); $top = @()
  $depth = 0; $ours = $false
  foreach ($l in $lines) {
    if ($depth -eq 0 -and $l -match '^\s*if\b.*\(\s*$') {
      $depth = 1
      $ours = [bool]($p.Block -and $l -match [regex]::Escape($p.Block))
      continue
    }
    if ($depth -gt 0) {
      if ($l -match '\(\s*$') { $depth++ }
      elseif ($l -match '^\s*\)') { $depth--; if ($depth -eq 0) { continue } }
      if ($ours -and $depth -eq 1) { $mine += $l }
      continue
    }
    $top += $l
  }
  $ordered = $mine + $top
  foreach ($l in $ordered) {
    if ($l -match $rx -and -not $result.Contains($Matches[1]) -and $Plumbing -notcontains $Matches[1]) {
      $result[$Matches[1]] = $Matches[2]
    }
  }
  return $result
}

# ---------------------------------------------------------------------------
# Settings
# ---------------------------------------------------------------------------

function Get-Settings {
  $s = [ordered]@{
    gameExe = ''; recent = @(); runner = $DefaultRunner
    action = $Actions[0]; profile = @($Profiles.Keys)[0]; console = $Consoles[0]
    titleArgs = ''; overrides = @{}
  }
  if (Test-Path $Settings) {
    try {
      $j = Get-Content -LiteralPath $Settings -Raw | ConvertFrom-Json
      foreach ($k in @('gameExe', 'runner', 'action', 'profile', 'console', 'titleArgs')) {
        if ($j.PSObject.Properties[$k] -and $j.$k) { $s[$k] = [string]$j.$k }
      }
      if ($j.PSObject.Properties['recent'] -and $j.recent) { $s.recent = @($j.recent | ForEach-Object { [string]$_ }) }
      if ($j.PSObject.Properties['overrides'] -and $j.overrides) {
        $o = @{}
        foreach ($pr in $j.overrides.PSObject.Properties) { $o[$pr.Name] = [string]$pr.Value }
        $s.overrides = $o
      }
    } catch { Write-Warning "Ignoring unreadable $Settings : $_" }
  }
  # A victory.exe saved by a launcher in another folder (an older release
  # unzipped elsewhere) would run that release's emulator with this one's
  # launcher: this folder's own, if it has one, instead.
  if ($s.runner -ne $DefaultRunner -and (Test-Path -LiteralPath $DefaultRunner)) {
    $full = try { [IO.Path]::GetFullPath($s.runner) } catch { '' }
    if (-not $full -or -not $full.StartsWith([IO.Path]::GetFullPath($Repo).TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
      $s.runner = $DefaultRunner
    }
  }
  if ($Actions -notcontains $s.action) { $s.action = $Actions[0] }
  if (-not $Profiles.Contains($s.profile)) { $s.profile = @($Profiles.Keys)[0] }
  if ($Consoles -notcontains $s.console) { $s.console = $Consoles[0] }
  return $s
}

function Save-Settings($s) {
  if (-not (Test-Path $DataDir)) { New-Item -ItemType Directory -Force $DataDir | Out-Null }
  ($s | ConvertTo-Json -Depth 4) | Set-Content -LiteralPath $Settings -Encoding UTF8
  $script:settingsStamp = Get-SettingsStamp
}

# When the settings file was last written (to notice changes made outside this window).
function Get-SettingsStamp {
  if (Test-Path -LiteralPath $Settings) { (Get-Item -LiteralPath $Settings).LastWriteTimeUtc.Ticks } else { 0 }
}

# ---------------------------------------------------------------------------
# The script a launch runs
# ---------------------------------------------------------------------------

# A value for `set "NAME=value"` in a batch file.
function ConvertTo-BatchValue([string]$v) {
  if ($v.Contains('"')) { throw "Values cannot contain double quotes: $v" }
  return $v.Replace('%', '%%')
}

# Returns @{ Script = <text>; Problems = <string[]> } for settings $s.
function New-LaunchScript($s) {
  $problems = @()
  $p = $Profiles[$s.profile]
  $runner = if ($s.runner) { $s.runner } else { $DefaultRunner }
  $exe = $s.gameExe
  $act = [array]::IndexOf($Actions, $s.action)
  $needsExe = $act -in 0, 1, 2
  if ($needsExe -and -not $exe) { $problems += 'Choose a game executable.' }
  elseif ($needsExe -and -not (Test-Path -LiteralPath $exe -PathType Leaf)) { $problems += "Executable not found: $exe" }
  $viaProfile = ($act -eq 0 -and $p.Script)
  if (-not (Test-Path -LiteralPath $runner -PathType Leaf)) {
    if ($viaProfile -and $runner -eq $DefaultRunner) {
      # (the profile script builds it with cargo when it is missing)
    } else { $problems += "victory.exe not found: $runner (use Build, or Browse to one)" }
  }
  foreach ($k in $s.overrides.Keys) {
    if ($k -notmatch '^[A-Za-z_][A-Za-z0-9_]*$') { $problems += "Bad variable name: '$k'" }
    if ([string]$s.overrides[$k] -match '"') { $problems += "$k : values cannot contain double quotes" }
  }
  if ($s.titleArgs -match '"') { $problems += 'Title arguments cannot contain double quotes.' }
  if ($problems) { return @{ Script = ''; Problems = $problems } }

  $gameDir = if ($exe) { Split-Path -Parent $exe } else { '' }
  $b = New-Object System.Text.StringBuilder
  $add = { param($line) [void]$b.AppendLine($line) }
  & $add '@echo off'
  & $add 'setlocal EnableExtensions DisableDelayedExpansion'
  & $add "rem Written by launcher\Launcher.ps1 on $(Get-Date -Format 'yyyy-MM-dd HH:mm'). Run it again to repeat this launch."
  # (no < > | & ^ in the title: cmd reads them as redirections and pipes)
  & $add ("title VIctory - " + ($s.action -replace '[<>|&^%]', ''))
  & $add "cd /d `"$Repo`""
  & $add ''
  & $add 'rem --- your overrides (the profile script keeps any variable already set) ---'
  foreach ($k in ($s.overrides.Keys | Sort-Object)) {
    & $add ("set `"{0}={1}`"" -f $k, (ConvertTo-BatchValue ([string]$s.overrides[$k])))
  }
  & $add ''

  $titleArgs = ''
  if ($s.titleArgs.Trim()) { $titleArgs = '-- ' + $s.titleArgs.Trim() }

  if ($viaProfile) {
    & $add ("set `"VICTORY_GAME_EXE={0}`"" -f (ConvertTo-BatchValue $exe))
    if ($runner -ne $DefaultRunner) { & $add ("set `"VICTORY_RUNNER={0}`"" -f (ConvertTo-BatchValue $runner)) }
    & $add "set `"VICTORY_CONSOLE_MODEL=$($s.console)`""
    if ($titleArgs) { & $add ("set `"VICTORY_RUN_ARGS={0}`"" -f (ConvertTo-BatchValue $titleArgs)) }
    & $add ("call `"{0}`" {1}" -f (Join-Path $Repo $p.Script), $p.Arg)
  } else {
    # victory.exe directly: the profile's defaults are written out here (shaders
    # translated with other switches than the run uses would not be found in the cache).
    $defaults = Get-ProfileDefaults $s.profile
    if ($defaults.Count) {
      & $add "rem --- defaults of $($p.Script) $($p.Arg) ---"
      foreach ($k in $defaults.Keys) {
        & $add ("if not defined {0} set `"{0}={1}`"" -f $k, $defaults[$k])
      }
    }
    & $add ("if not defined VICTORY_CACHE_DIR set `"VICTORY_CACHE_DIR={0}`"" -f (ConvertTo-BatchValue $DefaultCache))
    if ($gameDir) { & $add ("if not defined VICTORY_GAME_DIR set `"VICTORY_GAME_DIR={0}`"" -f (ConvertTo-BatchValue $gameDir)) }
    & $add ''
    switch ($act) {
      0 { & $add ("`"{0}`" run `"{1}`" --console {2} --execute {3}" -f $runner, $exe, $s.console, (ConvertTo-BatchValue $titleArgs)) }
      1 { & $add ("`"{0}`" shaders `"{1}`"" -f $runner, $gameDir) }
      2 { & $add ("`"{0}`" inspect `"{1}`" --imports" -f $runner, $exe) }
      3 { & $add ("`"{0}`" config" -f $runner) }
    }
  }
  & $add 'set "rc=%errorlevel%"'
  & $add 'echo.'
  & $add 'echo [launcher] Finished with exit code %rc%.'
  # A run that logs to a file gets its benchmark summary (bench-summary.ps1),
  # appended to bench-history.csv beside the log, with the switches it ran with.
  $logFile = [string]$s.overrides['VICTORY_LOG_FILE']
  if ($act -eq 0 -and $logFile) {
    $switches = (($s.overrides.Keys | Sort-Object | Where-Object { $_ -notmatch '^VICTORY_LOG' } | ForEach-Object { '{0}={1}' -f $_, $s.overrides[$_] }) -join ' ') -replace '[%"]', ''
    & $add ("powershell -NoProfile -ExecutionPolicy Bypass -File `"{0}`" -Log `"{1}`" -Switches `"{2}`"" -f (Join-Path $PSScriptRoot 'bench-summary.ps1'), $logFile, $switches)
  }
  & $add 'pause'
  & $add 'exit /b %rc%'
  return @{ Script = $b.ToString(); Problems = @() }
}

function Start-Script([string]$text, [string]$path) {
  if (-not (Test-Path $DataDir)) { New-Item -ItemType Directory -Force $DataDir | Out-Null }
  # ASCII-safe: cmd.exe reads batch files in the console code page.
  [IO.File]::WriteAllText($path, $text, [Text.Encoding]::Default)
  Start-Process -FilePath $env:ComSpec -ArgumentList '/c', "`"$path`"" -WorkingDirectory $Repo | Out-Null
}

# -CoreOnly: only the settings and script functions above (Steel.ps1 dot-sources them).
if ($CoreOnly) { return }

if ($DryRun) {
  $r = New-LaunchScript (Get-Settings)
  if ($r.Problems) { $r.Problems | ForEach-Object { Write-Output "PROBLEM: $_" } } else { Write-Output $r.Script }
  return
}

# ---------------------------------------------------------------------------
# Window
# ---------------------------------------------------------------------------

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

$state = Get-Settings
$script:settingsStamp = Get-SettingsStamp
$font = New-Object System.Drawing.Font('Segoe UI', 9)

$form = New-Object System.Windows.Forms.Form
$form.Text = 'VIctory LITE Launcher'
$form.Font = $font
$form.StartPosition = 'CenterScreen'
$form.Size = New-Object System.Drawing.Size(900, 760)
$form.MinimumSize = New-Object System.Drawing.Size(720, 600)

$table = New-Object System.Windows.Forms.TableLayoutPanel
$table.Dock = 'Fill'
$table.Padding = New-Object System.Windows.Forms.Padding(10)
$table.ColumnCount = 3
[void]$table.ColumnStyles.Add((New-Object System.Windows.Forms.ColumnStyle('AutoSize')))
[void]$table.ColumnStyles.Add((New-Object System.Windows.Forms.ColumnStyle('Percent', 100)))
[void]$table.ColumnStyles.Add((New-Object System.Windows.Forms.ColumnStyle('AutoSize')))
$form.Controls.Add($table)

function New-Label([string]$t) {
  $l = New-Object System.Windows.Forms.Label
  $l.Text = $t; $l.AutoSize = $true; $l.Anchor = 'Left'
  $l.Margin = New-Object System.Windows.Forms.Padding(0, 6, 8, 6)
  return $l
}
function New-Button([string]$t) {
  $b = New-Object System.Windows.Forms.Button
  $b.Text = $t; $b.AutoSize = $true
  return $b
}
function New-Combo([string[]]$items, [string]$selected, [bool]$editable = $false) {
  $c = New-Object System.Windows.Forms.ComboBox
  $c.DropDownStyle = if ($editable) { 'DropDown' } else { 'DropDownList' }
  $c.Dock = 'Fill'
  foreach ($i in $items) { [void]$c.Items.Add($i) }
  if ($editable) { $c.Text = $selected } else { $c.SelectedItem = $selected }
  return $c
}
function Add-Row($label, $control, $extra) {
  $r = $table.RowCount
  $table.RowCount = $r + 1
  [void]$table.RowStyles.Add((New-Object System.Windows.Forms.RowStyle('AutoSize')))
  $table.Controls.Add((New-Label $label), 0, $r)
  $table.Controls.Add($control, 1, $r)
  if ($extra) { $table.Controls.Add($extra, 2, $r) }
}

# Game executable: editable, with the recently used ones.
$exeBox = New-Combo $state.recent $state.gameExe $true
$exeBrowse = New-Button 'Browse...'
Add-Row 'Game executable' $exeBox $exeBrowse

# victory.exe
$runnerBox = New-Object System.Windows.Forms.TextBox
$runnerBox.Dock = 'Fill'; $runnerBox.Text = $state.runner
$runnerButtons = New-Object System.Windows.Forms.FlowLayoutPanel
$runnerButtons.AutoSize = $true; $runnerButtons.WrapContents = $false; $runnerButtons.Margin = New-Object System.Windows.Forms.Padding(0)
$runnerBrowse = New-Button 'Browse...'
$buildButton = New-Button 'Build'
$runnerButtons.Controls.AddRange([System.Windows.Forms.Control[]]@($runnerBrowse, $buildButton))
Add-Row 'victory.exe' $runnerBox $runnerButtons

$actionBox  = New-Combo $Actions $state.action
Add-Row 'Action' $actionBox $null
$profileBox = New-Combo @($Profiles.Keys) $state.profile
Add-Row 'Profile' $profileBox $null
$consoleBox = New-Combo $Consoles $state.console
Add-Row 'Console model' $consoleBox $null
$argsBox = New-Object System.Windows.Forms.TextBox
$argsBox.Dock = 'Fill'; $argsBox.Text = $state.titleArgs
Add-Row 'Title arguments' $argsBox $null

# Overrides grid: every variable the profile sets, plus any you add.
$gridLabel = New-Label 'Variables: type in "Override" to change a profile default; add new rows at the bottom; clear a cell to go back to the default.'
$gridLabel.AutoSize = $true
$r = $table.RowCount; $table.RowCount = $r + 1
[void]$table.RowStyles.Add((New-Object System.Windows.Forms.RowStyle('AutoSize')))
$table.Controls.Add($gridLabel, 0, $r); $table.SetColumnSpan($gridLabel, 3)

$filterBox = New-Object System.Windows.Forms.TextBox
$filterBox.Dock = 'Fill'
$onlyChanged = New-Object System.Windows.Forms.CheckBox
$onlyChanged.Text = 'Only overridden'; $onlyChanged.AutoSize = $true
Add-Row 'Filter' $filterBox $onlyChanged

$grid = New-Object System.Windows.Forms.DataGridView
$grid.Dock = 'Fill'
$grid.AllowUserToAddRows = $true
$grid.AllowUserToDeleteRows = $true
$grid.RowHeadersWidth = 24
$grid.AutoSizeColumnsMode = 'Fill'
$grid.SelectionMode = 'CellSelect'
$cName = New-Object System.Windows.Forms.DataGridViewTextBoxColumn
$cName.HeaderText = 'Variable'; $cName.FillWeight = 32
$cDefault = New-Object System.Windows.Forms.DataGridViewTextBoxColumn
$cDefault.HeaderText = 'Profile default'; $cDefault.ReadOnly = $true; $cDefault.FillWeight = 34
$cDefault.DefaultCellStyle.ForeColor = [System.Drawing.Color]::Gray
$cOverride = New-Object System.Windows.Forms.DataGridViewTextBoxColumn
$cOverride.HeaderText = 'Override'; $cOverride.FillWeight = 34
$grid.Columns.AddRange([System.Windows.Forms.DataGridViewColumn[]]@($cName, $cDefault, $cOverride))
$r = $table.RowCount; $table.RowCount = $r + 1
[void]$table.RowStyles.Add((New-Object System.Windows.Forms.RowStyle('Percent', 60)))
$table.Controls.Add($grid, 0, $r); $table.SetColumnSpan($grid, 3)

# Preview of the script a launch writes.
$preview = New-Object System.Windows.Forms.TextBox
$preview.Multiline = $true; $preview.ReadOnly = $true; $preview.ScrollBars = 'Both'; $preview.WordWrap = $false
$preview.Dock = 'Fill'
$preview.Font = New-Object System.Drawing.Font('Consolas', 9)
$r = $table.RowCount; $table.RowCount = $r + 1
[void]$table.RowStyles.Add((New-Object System.Windows.Forms.RowStyle('Percent', 40)))
$table.Controls.Add($preview, 0, $r); $table.SetColumnSpan($preview, 3)

$bottom = New-Object System.Windows.Forms.FlowLayoutPanel
$bottom.Dock = 'Fill'; $bottom.AutoSize = $true; $bottom.FlowDirection = 'RightToLeft'
$launchButton = New-Button 'Launch'
$launchButton.Font = New-Object System.Drawing.Font('Segoe UI', 9, [System.Drawing.FontStyle]::Bold)
$copyButton = New-Button 'Copy script'
$resetButton = New-Button 'Clear overrides'
$folderButton = New-Button 'Open settings folder'
$captureButton = New-Button 'Capture frame now'
$bottom.Controls.AddRange([System.Windows.Forms.Control[]]@($launchButton, $copyButton, $resetButton, $folderButton, $captureButton))
$status = New-Object System.Windows.Forms.Label
$status.AutoSize = $true; $status.Anchor = 'Left'; $status.ForeColor = [System.Drawing.Color]::DarkRed
$r = $table.RowCount; $table.RowCount = $r + 1
[void]$table.RowStyles.Add((New-Object System.Windows.Forms.RowStyle('AutoSize')))
$table.Controls.Add($status, 0, $r); $table.SetColumnSpan($status, 3)
$r = $table.RowCount; $table.RowCount = $r + 1
[void]$table.RowStyles.Add((New-Object System.Windows.Forms.RowStyle('AutoSize')))
$table.Controls.Add($bottom, 0, $r); $table.SetColumnSpan($bottom, 3)
$form.AcceptButton = $launchButton

# ---------------------------------------------------------------------------
# Behaviour
# ---------------------------------------------------------------------------

$script:loading = $false

# Overrides as typed in the grid (rows with a name and a non-empty override).
function Read-Overrides {
  $o = @{}
  foreach ($row in $grid.Rows) {
    if ($row.IsNewRow) { continue }
    $n = [string]$row.Cells[0].Value
    $v = [string]$row.Cells[2].Value
    if ($n.Trim() -and $v -ne '') { $o[$n.Trim()] = $v }
  }
  return $o
}

function Fill-Grid {
  $script:loading = $true
  $keep = $state.overrides
  $defaults = Get-ProfileDefaults $profileBox.SelectedItem
  $grid.Rows.Clear()
  $f = $filterBox.Text.Trim()
  $names = @($defaults.Keys) + @($keep.Keys | Where-Object { -not $defaults.Contains($_) } | Sort-Object)
  foreach ($n in $names) {
    $d = if ($defaults.Contains($n)) { $defaults[$n] } else { '' }
    $v = if ($keep.ContainsKey($n)) { $keep[$n] } else { '' }
    if ($f -and $n -notlike "*$f*") { continue }
    if ($onlyChanged.Checked -and $v -eq '') { continue }
    $i = $grid.Rows.Add($n, $d, $v)
    if ($defaults.Contains($n)) { $grid.Rows[$i].Cells[0].ReadOnly = $true }
    if ($v -ne '') { $grid.Rows[$i].DefaultCellStyle.BackColor = [System.Drawing.Color]::LightYellow }
  }
  $script:loading = $false
}

function Sync-State {
  $state.gameExe = $exeBox.Text.Trim().Trim('"')
  $state.runner = $runnerBox.Text.Trim().Trim('"')
  $state.action = [string]$actionBox.SelectedItem
  $state.profile = [string]$profileBox.SelectedItem
  $state.console = [string]$consoleBox.SelectedItem
  $state.titleArgs = $argsBox.Text
  # Rows hidden by the filter keep their overrides.
  $visible = @{}
  foreach ($row in $grid.Rows) { if (-not $row.IsNewRow -and $row.Cells[0].Value) { $visible[[string]$row.Cells[0].Value] = $true } }
  $o = Read-Overrides
  foreach ($k in $state.overrides.Keys) { if (-not $visible.ContainsKey($k) -and -not $o.ContainsKey($k)) { $o[$k] = $state.overrides[$k] } }
  $state.overrides = $o
  $consoleBox.Enabled = ($actionBox.SelectedIndex -eq 0)
  $argsBox.Enabled = ($actionBox.SelectedIndex -eq 0)
}

function Update-Preview {
  if ($script:loading) { return }
  Sync-State
  try {
    $r = New-LaunchScript $state
    if ($r.Problems) {
      $status.Text = $r.Problems[0]
      $preview.Text = ($r.Problems | ForEach-Object { "PROBLEM: $_" }) -join "`r`n"
      $launchButton.Enabled = $false
    } else {
      $status.Text = ''
      $preview.Text = $r.Script
      $launchButton.Enabled = $true
    }
  } catch {
    $status.Text = $_.Exception.Message
    $launchButton.Enabled = $false
  }
}

$exeBrowse.Add_Click({
  $d = New-Object System.Windows.Forms.OpenFileDialog
  $d.Title = 'Choose the title executable (or any PE file to inspect)'
  $d.Filter = 'Executables (*.exe)|*.exe|All files (*.*)|*.*'
  if ($exeBox.Text -and (Test-Path -LiteralPath (Split-Path -Parent $exeBox.Text) -ErrorAction SilentlyContinue)) {
    $d.InitialDirectory = Split-Path -Parent $exeBox.Text
  }
  if ($d.ShowDialog($form) -eq 'OK') { $exeBox.Text = $d.FileName; Update-Preview }
})
$runnerBrowse.Add_Click({
  $d = New-Object System.Windows.Forms.OpenFileDialog
  $d.Title = 'Choose victory.exe'
  $d.Filter = 'victory.exe|victory*.exe|Executables (*.exe)|*.exe'
  $d.InitialDirectory = $Repo
  if ($d.ShowDialog($form) -eq 'OK') { $runnerBox.Text = $d.FileName; Update-Preview }
})
$buildButton.Add_Click({
  $text = "@echo off`r`ntitle VIctory - cargo build`r`ncd /d `"$Repo`"`r`ncargo build --release --locked -p victory`r`necho.`r`necho [launcher] cargo finished with exit code %errorlevel%.`r`npause`r`n"
  Start-Script $text (Join-Path $DataDir 'build.cmd')
  $status.Text = 'Build started in a new window. Launch once it finishes.'
})
$launchButton.Add_Click({
  Update-Preview
  if (-not $launchButton.Enabled) { return }
  $r = New-LaunchScript $state
  if ($state.gameExe) {
    $state.recent = @(@($state.gameExe) + @($state.recent | Where-Object { $_ -and $_ -ne $state.gameExe }) | Select-Object -First 10)
    if (-not $exeBox.Items.Contains($state.gameExe)) { $exeBox.Items.Insert(0, $state.gameExe) }
  }
  Save-Settings $state
  Start-Script $r.Script $LastRun
  $status.ForeColor = [System.Drawing.Color]::DarkGreen
  $status.Text = "Started. Script saved to $LastRun"
})
$copyButton.Add_Click({ if ($preview.Text) { [System.Windows.Forms.Clipboard]::SetText($preview.Text) } })
$resetButton.Add_Click({
  $state.overrides = @{}
  foreach ($row in $grid.Rows) { if (-not $row.IsNewRow) { $row.Cells[2].Value = '' } }
  Fill-Grid; Update-Preview
})
$folderButton.Add_Click({
  if (-not (Test-Path $DataDir)) { New-Item -ItemType Directory -Force $DataDir | Out-Null }
  Start-Process explorer.exe $DataDir
})
# Frame capture (diagnostics build, VICTORY_RECORD=<folder>): the recorder starts
# when a file named "go" appears in that folder (docs/replay.md).
$captureButton.Add_Click({
  Sync-State
  $folder = [string]$state.overrides['VICTORY_RECORD']
  if (-not $folder) {
    $status.Text = 'Set VICTORY_RECORD to a capture folder (and run the diagnostics build) first.'
    return
  }
  try {
    if (-not (Test-Path -LiteralPath $folder)) { New-Item -ItemType Directory -Force -Path $folder | Out-Null }
    Set-Content -LiteralPath (Join-Path $folder 'go') -Value (Get-Date -Format o) -Encoding ASCII
    $status.ForeColor = [System.Drawing.Color]::DarkGreen
    $status.Text = "Started capture: the game stands still for a while; done when $folder has a capture-N folder with frame.bin."
  } catch { $status.Text = "Capture: $($_.Exception.Message)" }
})

# Settings written outside this window (by hand, or by Claude) are read again
# when the window gets focus, instead of being overwritten when it closes.
function Load-StateIntoWindow {
  $script:loading = $true
  $exeBox.Text = $state.gameExe
  $runnerBox.Text = $state.runner
  $actionBox.SelectedItem = $state.action
  $profileBox.SelectedItem = $state.profile
  $consoleBox.SelectedItem = $state.console
  $argsBox.Text = $state.titleArgs
  $script:loading = $false
  Fill-Grid
  Update-Preview
}
$form.Add_Activated({
  if ((Get-SettingsStamp) -ne $script:settingsStamp) {
    $script:state = Get-Settings
    $script:settingsStamp = Get-SettingsStamp
    Load-StateIntoWindow
    $status.ForeColor = [System.Drawing.Color]::DarkGreen
    $status.Text = 'Settings changed outside this window: reloaded.'
  }
})

$status.Add_TextChanged({ if ($status.Text -notlike 'Started*' -and $status.Text -notlike 'Build*') { $status.ForeColor = [System.Drawing.Color]::DarkRed } })
$exeBox.Add_TextChanged({ Update-Preview })
$runnerBox.Add_TextChanged({ Update-Preview })
$argsBox.Add_TextChanged({ Update-Preview })
$actionBox.Add_SelectedIndexChanged({ Update-Preview })
$consoleBox.Add_SelectedIndexChanged({ Update-Preview })
$profileBox.Add_SelectedIndexChanged({ Sync-State; Fill-Grid; Update-Preview })
$filterBox.Add_TextChanged({ Sync-State; Fill-Grid; Update-Preview })
$onlyChanged.Add_CheckedChanged({ Sync-State; Fill-Grid; Update-Preview })
$grid.Add_CellEndEdit({
  param($sender, $e)
  $row = $grid.Rows[$e.RowIndex]
  $row.DefaultCellStyle.BackColor = if ([string]$row.Cells[2].Value -ne '') { [System.Drawing.Color]::LightYellow } else { [System.Drawing.Color]::Empty }
  Update-Preview
})
$grid.Add_UserDeletedRow({ Update-Preview })
$form.Add_FormClosing({
  # (changed outside since this window last read or wrote it: keep that)
  if ((Get-SettingsStamp) -eq $script:settingsStamp) { Sync-State; Save-Settings $state }
})

Fill-Grid
Update-Preview
if ($Snapshot) {
  # Render the window to a PNG and close it (checks that the window builds).
  $form.Add_Shown({
    [System.Windows.Forms.Application]::DoEvents()
    $bmp = New-Object System.Drawing.Bitmap($form.Width, $form.Height)
    $form.DrawToBitmap($bmp, (New-Object System.Drawing.Rectangle(0, 0, $form.Width, $form.Height)))
    $bmp.Save($Snapshot, [System.Drawing.Imaging.ImageFormat]::Png)
    Write-Output "rows=$($grid.Rows.Count) launch=$($launchButton.Enabled) status='$($status.Text)'"
    $form.Close()
  })
}
[void]$form.ShowDialog()
