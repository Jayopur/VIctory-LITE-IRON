<#
  VIctory LITE Steel: the launcher, redone. Same settings file and the same
  launch scripts as Launcher.ps1 (its functions are loaded with -CoreOnly);
  a new window: Play, Tuning (the measured switches, explained), Benchmarks
  (bench-history.csv, unattended runs), Tools.

  Start it with Steel.cmd in the repository root.
  -Snapshot <file.png> renders the window to a PNG and closes it (for testing).
  -Page <Play|Tuning|Benchmarks|Tools> opens on that page.
#>
param([string]$Snapshot, [string]$Page = 'Play', [switch]$Check)

# Steel.cmd starts this with its console hidden: an error before the window
# shows would leave nothing on screen (a tester's steel-v2 "did not open").
# Any error that stops the script is written to steel-errors.log and shown
# in a message box. (-Check: everything but showing the window, for tests.)
trap {
  $msg = $_.Exception.Message
  $where = $_.InvocationInfo.PositionMessage
  try {
    $dir = Join-Path $env:LOCALAPPDATA 'VIctory'
    if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force $dir | Out-Null }
    Add-Content -LiteralPath (Join-Path $dir 'steel-errors.log') -Value ("{0}  start: {1}`r`n{2}" -f (Get-Date -Format o), $_.Exception.ToString(), $where)
  } catch {}
  if ($Check) { Write-Output "CHECK FAILED: $msg`r`n$where"; exit 1 }
  try {
    Add-Type -AssemblyName System.Windows.Forms
    [void][System.Windows.Forms.MessageBox]::Show("The VIctory LITE Steel launcher could not start:`r`n`r`n$msg`r`n`r`nDetails are in %LOCALAPPDATA%\VIctory\steel-errors.log. Please post that file with your report.", 'VIctory LITE Steel', 'OK', 'Error')
  } catch {}
  exit 1
}

. (Join-Path $PSScriptRoot 'Launcher.ps1') -CoreOnly
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
# An exception in an event handler is written to steel-errors.log and shown
# in the status bar, instead of a modal error box (which hides behind a
# full-screen game and holds the window).
[System.Windows.Forms.Application]::SetUnhandledExceptionMode([System.Windows.Forms.UnhandledExceptionMode]::CatchException)
[System.Windows.Forms.Application]::add_ThreadException({
  param($sender, $e)
  $log = Join-Path $env:LOCALAPPDATA 'VIctory\steel-errors.log'
  Add-Content -LiteralPath $log -Value ("{0}  {1}" -f (Get-Date -Format o), $e.Exception.ToString())
  if (Get-Variable status -Scope Script -ErrorAction SilentlyContinue) { $script:status.Text = "Error: $($e.Exception.Message)" }
})

# Benchmark logs: C:\Games\victory-logs where it exists (the test laptop), else logs\ in this folder.
$LogDir = if (Test-Path -LiteralPath 'C:\Games\victory-logs') { 'C:\Games\victory-logs' } else { Join-Path $Repo 'logs' }
$History = Join-Path $LogDir 'bench-history.csv'

# ---------------------------------------------------------------------------
# Look
# ---------------------------------------------------------------------------

function Rgb([int]$r, [int]$g, [int]$b) { [System.Drawing.Color]::FromArgb($r, $g, $b) }
$Pal = @{
  Bg = Rgb 18 21 26; Panel = Rgb 26 30 37; Card = Rgb 34 39 47; Edge = Rgb 52 59 70
  Text = Rgb 230 233 238; Muted = Rgb 140 150 164; Accent = Rgb 79 163 217; AccentDark = Rgb 44 104 148
  Good = Rgb 63 185 122; Warn = Rgb 224 162 63; Bad = Rgb 224 82 82; Field = Rgb 22 26 32
}
$F = @{
  Base = New-Object System.Drawing.Font('Segoe UI', 9.5)
  Small = New-Object System.Drawing.Font('Segoe UI', 8.5)
  Head = New-Object System.Drawing.Font('Segoe UI Semibold', 11)
  Title = New-Object System.Drawing.Font('Segoe UI Light', 24)
  Big = New-Object System.Drawing.Font('Segoe UI Semibold', 16)
  Mono = New-Object System.Drawing.Font('Consolas', 9)
}

function New-Lbl([string]$text, $font = $F.Base, $color = $Pal.Text) {
  $l = New-Object System.Windows.Forms.Label
  $l.Text = $text; $l.Font = $font; $l.ForeColor = $color; $l.AutoSize = $true; $l.BackColor = [System.Drawing.Color]::Transparent
  return $l
}
function New-Btn([string]$text, $back = $Pal.Card, [int]$w = 0) {
  $b = New-Object System.Windows.Forms.Button
  $b.Text = $text; $b.FlatStyle = 'Flat'; $b.BackColor = $back; $b.ForeColor = $Pal.Text; $b.Font = $F.Base
  $b.FlatAppearance.BorderColor = $Pal.Edge; $b.FlatAppearance.MouseOverBackColor = $Pal.AccentDark
  $b.Cursor = [System.Windows.Forms.Cursors]::Hand; $b.Height = 30
  if ($w) { $b.Width = $w } else { $b.AutoSize = $true }
  return $b
}
function New-Field([string]$text) {
  $t = New-Object System.Windows.Forms.TextBox
  $t.Text = $text; $t.BackColor = $Pal.Field; $t.ForeColor = $Pal.Text; $t.BorderStyle = 'FixedSingle'; $t.Font = $F.Base
  return $t
}
function New-Pick([string[]]$items, [string]$selected, [bool]$edit = $false) {
  $c = New-Object System.Windows.Forms.ComboBox
  $c.DropDownStyle = if ($edit) { 'DropDown' } else { 'DropDownList' }
  $c.FlatStyle = 'Flat'; $c.BackColor = $Pal.Field; $c.ForeColor = $Pal.Text; $c.Font = $F.Base
  foreach ($i in $items) { [void]$c.Items.Add($i) }
  if ($edit) { $c.Text = $selected } elseif ($selected -and $c.Items.Contains($selected)) { $c.SelectedItem = $selected } elseif ($c.Items.Count) { $c.SelectedIndex = 0 }
  return $c
}
# A card: a dark panel with a heading, holding rows laid out top to bottom.
function New-Card([string]$heading, [int]$height) {
  $p = New-Object System.Windows.Forms.Panel
  $p.BackColor = $Pal.Card; $p.Height = $height; $p.Dock = 'Top'; $p.Padding = New-Object System.Windows.Forms.Padding(16, 40, 16, 12)
  $h = New-Lbl $heading $F.Head $Pal.Accent
  $h.Location = New-Object System.Drawing.Point(16, 10)
  $p.Controls.Add($h)
  $p.Add_Paint({ param($s, $e) $e.Graphics.DrawRectangle((New-Object System.Drawing.Pen($Pal.Edge)), 0, 0, $s.Width - 1, $s.Height - 1) })
  return $p
}
function New-Gap([int]$h = 12) { $g = New-Object System.Windows.Forms.Panel; $g.Height = $h; $g.Dock = 'Top'; $g.BackColor = $Pal.Panel; return $g }
# Controls stacked top to bottom inside a card (Dock=Top adds in reverse).
function Add-Stack($parent, [object[]]$controls) {
  [array]::Reverse($controls)
  foreach ($c in $controls) { $c.Dock = 'Top'; $parent.Controls.Add($c) }
}
# A labelled row: label on the left, the control filling the rest, optional buttons right.
function New-Row([string]$label, $control, [object[]]$right = @()) {
  $row = New-Object System.Windows.Forms.TableLayoutPanel
  $row.Height = 36; $row.ColumnCount = 3; $row.BackColor = $Pal.Card
  [void]$row.ColumnStyles.Add((New-Object System.Windows.Forms.ColumnStyle('Absolute', 150)))
  [void]$row.ColumnStyles.Add((New-Object System.Windows.Forms.ColumnStyle('Percent', 100)))
  [void]$row.ColumnStyles.Add((New-Object System.Windows.Forms.ColumnStyle('AutoSize')))
  $l = New-Lbl $label $F.Base $Pal.Muted; $l.Anchor = 'Left'
  $row.Controls.Add($l, 0, 0)
  $control.Dock = 'Fill'; $control.Margin = New-Object System.Windows.Forms.Padding(0, 4, 8, 4)
  $row.Controls.Add($control, 1, 0)
  if ($right.Count) {
    $flow = New-Object System.Windows.Forms.FlowLayoutPanel
    $flow.AutoSize = $true; $flow.WrapContents = $false; $flow.BackColor = $Pal.Card; $flow.Margin = New-Object System.Windows.Forms.Padding(0, 2, 0, 0)
    foreach ($b in $right) { $flow.Controls.Add($b) }
    $row.Controls.Add($flow, 2, 0)
  }
  return $row
}

# ---------------------------------------------------------------------------
# Window frame: header, side menu, pages, status bar
# ---------------------------------------------------------------------------

$state = Get-Settings
$script:settingsStamp = Get-SettingsStamp

$form = New-Object System.Windows.Forms.Form
$form.Text = 'VIctory LITE Steel'
$form.StartPosition = 'CenterScreen'
$form.Size = New-Object System.Drawing.Size(1080, 780)
$form.MinimumSize = New-Object System.Drawing.Size(900, 640)
$form.BackColor = $Pal.Bg; $form.ForeColor = $Pal.Text; $form.Font = $F.Base

$header = New-Object System.Windows.Forms.Panel
$header.Dock = 'Top'; $header.Height = 84
$header.Add_Paint({
  param($s, $e)
  $g = $e.Graphics
  $g.SmoothingMode = 'AntiAlias'; $g.TextRenderingHint = 'ClearTypeGridFit'
  $rect = New-Object System.Drawing.Rectangle(0, 0, $s.Width, $s.Height)
  $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush($rect, (Rgb 46 62 80), (Rgb 16 19 24), 0.0)
  $g.FillRectangle($brush, $rect)
  # Brushed-steel lines.
  for ($y = 0; $y -lt $s.Height; $y += 3) {
    $g.DrawLine((New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(10, 255, 255, 255))), 0, $y, $s.Width, $y)
  }
  $g.FillRectangle((New-Object System.Drawing.SolidBrush($Pal.Accent)), 0, $s.Height - 3, $s.Width, 3)
  $g.DrawString('VIctory LITE', $F.Title, (New-Object System.Drawing.SolidBrush($Pal.Text)), 22, 14)
  $w = $g.MeasureString('VIctory LITE ', $F.Title).Width
  $g.DrawString('STEEL', (New-Object System.Drawing.Font('Segoe UI Black', 24)), (New-Object System.Drawing.SolidBrush($Pal.Accent)), 18 + $w, 14)
  $g.DrawString('Xbox Series compatibility layer  |  tuned for 4 GB VRAM / 16 GB RAM', $F.Small, (New-Object System.Drawing.SolidBrush($Pal.Muted)), 26, 58)
})

$menu = New-Object System.Windows.Forms.Panel
$menu.Dock = 'Left'; $menu.Width = 176; $menu.BackColor = $Pal.Panel; $menu.Padding = New-Object System.Windows.Forms.Padding(0, 14, 0, 0)

$statusBar = New-Object System.Windows.Forms.Panel
$statusBar.Dock = 'Bottom'; $statusBar.Height = 30; $statusBar.BackColor = $Pal.Panel
$status = New-Lbl 'Ready.' $F.Small $Pal.Muted
$status.Location = New-Object System.Drawing.Point(14, 7)
$statusBar.Controls.Add($status)
function Say([string]$text, $color = $Pal.Muted) { $status.Text = $text; $status.ForeColor = $color }

$content = New-Object System.Windows.Forms.Panel
$content.Dock = 'Fill'; $content.BackColor = $Pal.Panel; $content.Padding = New-Object System.Windows.Forms.Padding(20, 18, 20, 12)

$form.Controls.Add($content); $form.Controls.Add($menu); $form.Controls.Add($statusBar); $form.Controls.Add($header)

$pages = [ordered]@{}
$menuButtons = @{}
function Show-Page([string]$name) {
  foreach ($k in $pages.Keys) { $pages[$k].Visible = ($k -eq $name) }
  foreach ($k in $menuButtons.Keys) {
    $b = $menuButtons[$k]
    $b.BackColor = if ($k -eq $name) { $Pal.Card } else { $Pal.Panel }
    $b.ForeColor = if ($k -eq $name) { $Pal.Accent } else { $Pal.Text }
  }
  # Open at the top, with focus on the menu (a field lower down would scroll the page there).
  $pages[$name].AutoScrollPosition = New-Object System.Drawing.Point(0, 0)
  $form.ActiveControl = $menuButtons[$name]
  if ($name -eq 'Benchmarks') { Load-History }
  if ($name -eq 'Tools') { Update-Preview }
}
foreach ($name in @('Tools', 'Benchmarks', 'Tuning', 'Play')) {
  $b = New-Object System.Windows.Forms.Button
  $b.Text = "   $name"; $b.TextAlign = 'MiddleLeft'; $b.Dock = 'Top'; $b.Height = 44
  $b.FlatStyle = 'Flat'; $b.FlatAppearance.BorderSize = 0; $b.FlatAppearance.MouseOverBackColor = $Pal.Card
  $b.Font = $F.Head; $b.BackColor = $Pal.Panel; $b.ForeColor = $Pal.Text; $b.Cursor = [System.Windows.Forms.Cursors]::Hand
  $b.Tag = $name
  $b.Add_Click({ param($s) Show-Page $s.Tag })
  $menu.Controls.Add($b)
  $menuButtons[$name] = $b
  $p = New-Object System.Windows.Forms.Panel
  $p.Dock = 'Fill'; $p.BackColor = $Pal.Panel; $p.AutoScroll = $true; $p.Visible = $false
  $content.Controls.Add($p)
  $pages[$name] = $p
}

# ---------------------------------------------------------------------------
# Play
# ---------------------------------------------------------------------------

$play = $pages['Play']
$exeBox = New-Pick $state.recent $state.gameExe $true
$exeBrowse = New-Btn 'Browse'
$runnerBox = New-Field $state.runner
$runnerBrowse = New-Btn 'Browse'
$buildButton = New-Btn 'Build'
$gameCard = New-Card 'STEP 1 - YOUR GAME FILE (game_scarlett_master.exe from your own dump)' 92
Add-Stack $gameCard @((New-Row 'Game executable' $exeBox @($exeBrowse)))
# The runner, console, profile and action: set by the tier and the release
# folder; on the Tools page for those who build or test.
$runnerCard = New-Card 'ADVANCED - VICTORY.EXE (the one beside Steel.cmd is used; change only if you build your own)' 92
Add-Stack $runnerCard @((New-Row 'victory.exe' $runnerBox @($runnerBrowse, $buildButton)))

$consoleBox = New-Pick $Consoles $state.console
$profileBox = New-Pick @($Profiles.Keys) $state.profile
$actionBox = New-Pick $Actions $state.action
$argsBox = New-Field $state.titleArgs
$modeCard = New-Card 'ADVANCED - MODE (the tier sets console and profile for you)' 204
Add-Stack $modeCard @((New-Row 'Console' $consoleBox), (New-Row 'Profile' $profileBox), (New-Row 'Action' $actionBox), (New-Row 'Title arguments' $argsBox))

$launchCard = New-Card 'STEP 3 - PLAY' 120
$playButton = New-Btn 'PLAY' $Pal.Accent 220
$playButton.Height = 52; $playButton.Font = $F.Big; $playButton.FlatAppearance.BorderColor = $Pal.Accent
$playButton.Location = New-Object System.Drawing.Point(16, 44)
$captureButton = New-Btn 'Capture frame now'
$launchHint = New-Lbl 'Opens the game in its own window. The first start builds shaders for a few minutes: low FPS and missing objects until then.' $F.Small $Pal.Muted
$launchHint.Location = New-Object System.Drawing.Point(252, 52); $launchHint.MaximumSize = New-Object System.Drawing.Size(600, 0)
$launchCard.Controls.AddRange([System.Windows.Forms.Control[]]@($playButton, $launchHint))

$checkCard = New-Card 'SYSTEM CHECK' 186
$checkText = New-Lbl '' $F.Base $Pal.Text
$checkText.Location = New-Object System.Drawing.Point(16, 42)
$checkRefresh = New-Btn 'Check again'
$checkCard.Controls.AddRange([System.Windows.Forms.Control[]]@($checkText, $checkRefresh))
$checkRefresh.Location = New-Object System.Drawing.Point(16, 146)

# ---- Machine tier: one click sets the profile, console and the tier's switches.
# Keys a tier owns: picking a tier sets these (or clears them to the profile's
# default); every other override is left as it is.
# Everything built to take load off the graphics card, the CPU and RAM: on in
# every tier, so every tester gets it. (Label, variable, value.)
$Relief = @(
  @('Gathering (game memory kept in one piece)', 'VICTORY_GATHER', '2'),
  @('Card steps (GPU reads done on the GPU)', 'VICTORY_CARD_STEPS', '2'),
  @('GPU-side constants (no CPU waits)', 'VICTORY_ROOT_CBV_GPU', '1'),
  @('Window reuse (no double copies)', 'VICTORY_WINDOW_REUSE', '1'),
  @('Frame pipelining (the game prepares the next frame while the card draws)', 'VICTORY_SUBMIT_FRAMES', '2'),
  @('Deeper submission queue for pipelining', 'VICTORY_SUBMIT_DEPTH', '128'),
  @('Descriptor pass at submission (game threads do not wait)', 'VICTORY_COMING_AT_SUBMIT', '1'),
  @('Arena refreshed from its writers (no guards there)', 'VICTORY_ARENA_UPLOAD', '1'),
  @('Descriptor heap hooks (only changed slots are read)', 'VICTORY_HEAP_HOOKS', '1'),
  @('Texture uploads go first in their submission (fewer one-frame blanks)', 'VICTORY_PRELUDE_UPLOADS', '1'),
  @('A texture slot keeps showing its old texture until the new one is ready', 'VICTORY_KEEP_SHOWN', '2')
)
$TierKeys = @('VICTORY_TEXTURE_MAX_DIM', 'VICTORY_TEXTURE_MAX_DIM_AUX', 'VICTORY_VRAM_BUDGET_MB', 'VICTORY_RENDER_SCALE',
  'VICTORY_DISPLAY_MODE', 'VICTORY_PIN_MB', 'VICTORY_WIDE_THREADS', 'VICTORY_TEXTURE_ROOM_PERCENT', 'VICTORY_TEXTURE_STAGE_MB',
  'VICTORY_TEXTURE_AWAY_MS', 'VICTORY_POOL_MIRROR', 'VICTORY_POOL_MIRROR_CARD_MB',
  # Built and working, measured as costing more than they save on a 4 GB card (2026-12-02): picking a tier turns them off.
  'VICTORY_HEAT_PLACE', 'VICTORY_HEAT_KEEP', 'VICTORY_CARD_FIT') + @($Relief | ForEach-Object { $_[1] })
$Tiers = [ordered]@{
  'LOW' = @{
    What = '4 GB graphics card or less, 16 GB RAM or less (laptops, older desktops). Measured on an RTX 3050 Ti laptop: ~12.5 FPS.'
    Looks = 'Textures up to 256 px, game drawn at 60% of 1600x900, Series S.'
    Profile = '4 GB VRAM / 16 GB RAM (Play-4GB-VRAM.cmd)'; Console = 'series-s'
    Set = @{ VICTORY_TEXTURE_MAX_DIM = '256'; VICTORY_TEXTURE_MAX_DIM_AUX = '128'; VICTORY_VRAM_BUDGET_MB = '3000'; VICTORY_RENDER_SCALE = '0.6'
      VICTORY_DISPLAY_MODE = '1600x900'; VICTORY_PIN_MB = '384'; VICTORY_WIDE_THREADS = '12'; VICTORY_TEXTURE_ROOM_PERCENT = '85'
      VICTORY_TEXTURE_STAGE_MB = '128'; VICTORY_TEXTURE_AWAY_MS = '8000'; VICTORY_POOL_MIRROR = '1277' }
  }
  'MID' = @{
    What = '6-8 GB graphics card, 16-32 GB RAM (RTX 3060 Ti / 4060 / RX 6600 class).'
    Looks = 'Textures up to 1024 px, game drawn at 70% of 1920x1080, Series S.'
    Profile = '4 GB VRAM / 16 GB RAM (Play-4GB-VRAM.cmd)'; Console = 'series-s'
    Set = @{ VICTORY_TEXTURE_MAX_DIM = '1024'; VICTORY_TEXTURE_MAX_DIM_AUX = '512'; VICTORY_RENDER_SCALE = '0.7'
      VICTORY_DISPLAY_MODE = '1920x1080'; VICTORY_POOL_MIRROR = '1277'; VICTORY_POOL_MIRROR_CARD_MB = '1024' }
  }
  'HIGH' = @{
    What = '10 GB graphics card or more, 32 GB RAM (RTX 3080 / 4070 / 5070 class).'
    Looks = 'Full textures, full resolution at 1920x1080, Series X.'
    Profile = 'Upstream high VRAM (Play-VIctory.cmd)'; Console = 'series-x'
    Set = @{ VICTORY_DISPLAY_MODE = '1920x1080'; VICTORY_POOL_MIRROR = '2199'; VICTORY_POOL_MIRROR_CARD_MB = '2048' }
  }
}
foreach ($t in $Tiers.Values) { foreach ($r in $Relief) { $t.Set[$r[1]] = $r[2] } }
# Every feature of ours that moves the title's memory, changes its code or
# reorders its work is off: for PCs where a tier does not start.
$Tiers['SAFE'] = @{
  What = 'If the game does not start: turns off every feature we have only tested on one PC. Slower.'
  Looks = 'Textures up to 256 px, game drawn at 60% of 1600x900, Series S.'
  Profile = '4 GB VRAM / 16 GB RAM (Play-4GB-VRAM.cmd)'; Console = 'series-s'
  Set = @{ VICTORY_TEXTURE_MAX_DIM = '256'; VICTORY_TEXTURE_MAX_DIM_AUX = '128'; VICTORY_RENDER_SCALE = '0.6'; VICTORY_DISPLAY_MODE = '1600x900'
    VICTORY_CARD_STEPS = '0'; VICTORY_GATHER = '0'; VICTORY_ROOT_CBV_GPU = '0'; VICTORY_WINDOW_REUSE = '0'; VICTORY_SUBMIT_FRAMES = '1'
    VICTORY_COMING_AT_SUBMIT = '0'; VICTORY_ARENA_UPLOAD = '0'; VICTORY_HEAP_HOOKS = '0'; VICTORY_POOL_MIRROR = '0' }
}
$SteelFile = Join-Path $DataDir 'steel.json'
# Raised whenever the tiers' settings change: a saved tier is applied again.
$TierVersion = 10

# The PC's graphics memory (the largest card's; nvidia-smi, else the display
# adapters' registry entries, which hold 64-bit sizes) and RAM, in GB.
function Get-Hardware {
  $vram = 0
  try {
    $q = & nvidia-smi --query-gpu=memory.total --format=csv,noheader,nounits 2>$null
    if ($q) { $vram = [math]::Round(([int](@($q)[0].Trim())) / 1024, 1) }
  } catch {}
  # Without nvidia-smi (AMD, Intel, some NVIDIA installs): the adapters'
  # registry entries. Not every subkey has the value (one is "Properties"),
  # and reading a missing one under strict mode stopped the whole launcher
  # before its window showed: steel-v2 "did not open" on such PCs.
  if (-not $vram) {
    try {
      $key = 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}'
      foreach ($sub in @(Get-ChildItem $key -ErrorAction SilentlyContinue)) {
        $props = Get-ItemProperty -LiteralPath $sub.PSPath -ErrorAction SilentlyContinue
        if ($props -and $props.PSObject.Properties['HardwareInformation.qwMemorySize']) {
          $v = $props.PSObject.Properties['HardwareInformation.qwMemorySize'].Value
          if ($v -is [array]) { $v = [BitConverter]::ToUInt64([byte[]]$v, 0) }
          if ($v) { $vram = [math]::Max($vram, [math]::Round([double]$v / 1GB, 1)) }
        }
      }
    } catch {}
  }
  $gpu = 'graphics card not detected'
  try {
    $c = Get-CimInstance Win32_VideoController -ErrorAction Stop | Sort-Object AdapterRAM -Descending | Select-Object -First 1
    if ($c -and $c.Name) { $gpu = [string]$c.Name }
  } catch {}
  # An NVIDIA card: its own name, memory, generation and power limit. (Windows'
  # list caps AdapterRAM at 4 GB, so on a laptop with a built-in GPU it could
  # name the wrong card.)
  $nv = Get-NvidiaCard
  if ($nv) { $gpu = $nv.Name; $vram = $nv.MemGB }
  $ram = 16
  try { $ram = [math]::Round((Get-CimInstance Win32_ComputerSystem -ErrorAction Stop).TotalPhysicalMemory / 1GB) } catch {}
  return @{ Vram = $vram; Ram = $ram; Gpu = $gpu; Nvidia = $nv }
}

# The NVIDIA card with the most memory, from nvidia-smi: name, memory (GB),
# generation (compute capability, e.g. 8.6 for RTX 30) and power limit (W).
# $null without one. Older drivers do not know compute_cap: asked again without it.
function Get-NvidiaCard {
  $rows = $null
  foreach ($fields in @('name,memory.total,compute_cap,enforced.power.limit,power.max_limit', 'name,memory.total')) {
    try {
      $q = & nvidia-smi "--query-gpu=$fields" --format=csv,noheader,nounits 2>$null
      if ($LASTEXITCODE -eq 0 -and $q) { $rows = @($q); break }
    } catch {}
  }
  if (-not $rows) { return $null }
  $best = $null
  foreach ($row in $rows) {
    $p = @(([string]$row).Split(',') | ForEach-Object { $_.Trim() })
    $mb = 0; [void][int]::TryParse($p[1], [ref]$mb)
    $cap = 0.0; $watts = 0.0; $most = 0.0
    $inv = [Globalization.CultureInfo]::InvariantCulture; $num = [Globalization.NumberStyles]::Float
    if ($p.Count -ge 3) { [void][double]::TryParse($p[2], $num, $inv, [ref]$cap) }
    if ($p.Count -ge 4) { [void][double]::TryParse($p[3], $num, $inv, [ref]$watts) }
    if ($p.Count -ge 5) { [void][double]::TryParse($p[4], $num, $inv, [ref]$most) }
    $card = @{ Name = $p[0]; MemGB = [math]::Round($mb / 1024, 1); Cap = $cap; Watts = [math]::Round($watts); MostWatts = [math]::Round($most); Laptop = ($p[0] -match 'Laptop|Max-Q|Mobile') }
    if (-not $best -or $card.MemGB -gt $best.MemGB) { $best = $card }
  }
  return $best
}

# NVIDIA tuning laid over a tier: what the tier set for the 4 GB laptop it was
# measured on, fitted to the card actually in this PC. Returns the switches to
# set, the ones to clear and plain notes for the window.
#   - Pool mirror on the card: the whole pool when it fits in a quarter of the
#     card's memory (6 GB and up), else what the tier set.
#   - Card memory cap (VICTORY_VRAM_BUDGET_MB, 3000 in LOW for 4 GB cards):
#     cleared on 5 GB and up, so the layer uses the card's real budget.
#   - Heat placement (read-mostly game memory gets a copy on the card): on with
#     8 GB and up. It cost ~0.5 FPS on the full 4 GB card; a card with room is
#     what it was built for. Not measured on such a card yet.
#   - Notes: no mesh shaders before RTX 20 / GTX 16 (compute capability 7.5),
#     no ray tracing on GTX 16, and a card held under 60% of its power limit.
function Get-NvidiaTuning([string]$t) {
  $out = @{ Set = @{}; Clear = @(); Notes = @() }
  $nv = $script:hw.Nvidia
  if (-not $nv -or $t -eq 'SAFE') { return $out }
  $gb = $nv.MemGB
  $pool = [int]$Tiers[$t].Set['VICTORY_POOL_MIRROR']
  if ($pool -gt 0 -and $gb -ge 5) {
    $quarter = [int]($gb * 1024 / 4)
    if ($quarter -ge $pool) { $out.Set['VICTORY_POOL_MIRROR_CARD_MB'] = [string]$pool; $out.Notes += "whole $pool MB pool kept on the card" }
  }
  if ($gb -ge 5 -and $Tiers[$t].Set.Contains('VICTORY_VRAM_BUDGET_MB')) { $out.Clear += 'VICTORY_VRAM_BUDGET_MB'; $out.Notes += "no 3,000 MB cap: the card's own $gb GB budget is used" }
  if ($gb -ge 8) { $out.Set['VICTORY_HEAT_PLACE'] = '1'; $out.Notes += 'heat placement on (card has room; not measured on such a card yet)' }
  if ($nv.Cap -gt 0 -and $nv.Cap -lt 7.5) { $out.Notes += 'WARNING: this card has no mesh shaders (needs GTX 16 / RTX 20 or newer); most of the world will not draw' }
  if ($nv.Name -match 'GTX') { $out.Notes += 'GTX card: no ray tracing, leave Ray tracing off' }
  if ($nv.Watts -gt 0 -and $nv.MostWatts -gt 0 -and $nv.Watts -lt 0.6 * $nv.MostWatts) { $out.Notes += "card held at $($nv.Watts) W of its $($nv.MostWatts) W: plug in and pick Best performance in Windows (and in the laptop maker's app)" }
  return $out
}
function Get-SuggestedTier($hw) {
  if ($hw.Vram -ge 10 -and $hw.Ram -ge 24) { return 'HIGH' }
  if ($hw.Vram -ge 6) { return 'MID' }
  return 'LOW'
}

$tierCard = New-Card 'STEP 2 - YOUR MACHINE (picked for you on first start; everything else is filled in)' 236
$tierButtons = @{}
$tx = 16
foreach ($t in $Tiers.Keys) {
  $b = New-Btn $t $Pal.Card 150
  $b.Height = 44; $b.Font = $F.Head; $b.Tag = $t
  $b.Location = New-Object System.Drawing.Point($tx, 42)
  $tierCard.Controls.Add($b); $tierButtons[$t] = $b
  $tx += 162
}
$tierWhat = New-Lbl '' $F.Base $Pal.Text
$tierWhat.Location = New-Object System.Drawing.Point(16, 98); $tierWhat.MaximumSize = New-Object System.Drawing.Size(720, 0)
$tierSet = New-Lbl '' $F.Small $Pal.Good
$tierSet.Location = New-Object System.Drawing.Point(16, 126); $tierSet.MaximumSize = New-Object System.Drawing.Size(720, 0)
$tierDetected = New-Lbl '' $F.Small $Pal.Muted
$tierDetected.Location = New-Object System.Drawing.Point(16, 204)
$tierCard.Controls.AddRange([System.Windows.Forms.Control[]]@($tierWhat, $tierSet, $tierDetected))

function Show-Tier([string]$t) {
  foreach ($k in $tierButtons.Keys) {
    $on = ($k -eq $t)
    $tierButtons[$k].BackColor = if ($on) { $Pal.Accent } else { $Pal.Card }
    $tierButtons[$k].FlatAppearance.BorderColor = if ($on) { $Pal.Accent } else { $Pal.Edge }
  }
  if ($t -and $Tiers.Contains($t)) {
    $tierWhat.Text = $Tiers[$t].What
    $tierSet.Text = "Set for you: $($Tiers[$t].Looks)`r`n" + $(if ($t -eq 'SAFE') { 'Off: gathering, pool mirror, arena upload, heap hooks, card steps, frames ahead.' } else { 'On: ' + (($Relief | ForEach-Object { $_[0] }) -join '; ') + '.' })
  } else {
    $tierWhat.Text = 'Pick the tier that matches this PC.'
    $tierSet.Text = ''
  }
}

# Applies tier `t`: profile, console, the tier's keys; saves which tier it was.
function Set-Tier([string]$t) {
  $tier = $Tiers[$t]
  $script:loading = $true
  if ($profileBox.Items.Contains($tier.Profile)) { $profileBox.SelectedItem = $tier.Profile }
  if ($consoleBox.Items.Contains($tier.Console)) { $consoleBox.SelectedItem = $tier.Console }
  $script:loading = $false
  Sync-State
  foreach ($k in $TierKeys) { [void]$state.overrides.Remove($k) }
  foreach ($k in $tier.Set.Keys) { $state.overrides[$k] = $tier.Set[$k] }
  $nvTune = Get-NvidiaTuning $t
  foreach ($k in $nvTune.Clear) { [void]$state.overrides.Remove($k) }
  foreach ($k in $nvTune.Set.Keys) { $state.overrides[$k] = $nvTune.Set[$k] }
  $state.profile = $tier.Profile; $state.console = $tier.Console
  Fill-Grid; Fill-Switches; Update-Preview
  Save-Settings $state
  try { (@{ tier = $t; version = $TierVersion } | ConvertTo-Json) | Set-Content -LiteralPath $SteelFile -Encoding UTF8 } catch {}
  Show-Tier $t
  $nvSaid = if ($nvTune.Notes.Count) { " NVIDIA tuning: $($nvTune.Notes -join '; ')." } else { '' }
  Say "$t settings applied: profile, console and $($tier.Set.Count) switches.$nvSaid Your other overrides are kept." $Pal.Good
}

Add-Stack $play @($gameCard, (New-Gap), $tierCard, (New-Gap), $launchCard, (New-Gap), $checkCard)

# What else is using the card and the PC: anything else on the card skews
# every frame (a hidden miner held 2.3 GB of it once).
function Update-Check {
  $lines = @(); $color = $Pal.Good
  try {
    $q = & nvidia-smi --query-gpu=memory.used,memory.total,utilization.gpu,temperature.gpu --format=csv,noheader,nounits 2>$null
    if ($q) {
      $v = ($q -split ',') | ForEach-Object { $_.Trim() }
      $lines += "GPU: $($v[0]) of $($v[1]) MB in use, $($v[2])% busy, $($v[3]) C"
      if ([int]$v[0] -gt 300 -and -not (Get-Process victory -ErrorAction SilentlyContinue)) {
        $lines += "   Something else is using the GPU with the game closed. Check Task Manager before playing."
        $color = $Pal.Bad
      }
    }
  } catch { $lines += 'GPU: nvidia-smi not available.' }
  try {
    $os = Get-CimInstance Win32_OperatingSystem -ErrorAction Stop
    $free = [math]::Round($os.FreePhysicalMemory / 1MB, 1); $total = [math]::Round($os.TotalVisibleMemorySize / 1MB, 1)
    $lines += "RAM: $free of $total GB free"
  } catch { $lines += 'RAM: not readable on this PC.' }
  $heavy = @('chrome', 'msedge', 'Discord', 'qbittorrent', 'Steam', 'OneDrive', 'Teams') | ForEach-Object {
    $p = Get-Process $_ -ErrorAction SilentlyContinue
    if ($p) { '{0} ({1:N0} MB)' -f $_, (($p | Measure-Object WorkingSet64 -Sum).Sum / 1MB) }
  }
  if ($heavy) {
    $lines += "Running beside the game: $($heavy -join ', ')"
    $lines += '   Closing them frees RAM: this laptop pages to disk when the game, the layer and other programs pass 16 GB.'
    if ($color -eq $Pal.Good) { $color = $Pal.Warn }
  } else { $lines += 'No heavy programs running beside the game.' }
  $checkText.Text = $lines -join "`r`n"; $checkText.ForeColor = $color
}

# ---------------------------------------------------------------------------
# Tuning: the measured switches, then every variable
# ---------------------------------------------------------------------------

$tuning = $pages['Tuning']
# name, label, kind (toggle: on/off values; number; text), on value, off value, what it does, what was measured
$Switches = @(
  @{ N = 'VICTORY_CARD_STEPS'; L = 'Card steps'; K = 'toggle'; On = '2'; Off = '0'; D = 'Reads of memory the GPU is still writing are done on the GPU, behind that work, instead of making the CPU wait.'; M = 'Measured: 6.4 -> 7.6 FPS (best so far)'; MC = 'Good' },
  @{ N = 'VICTORY_GATHER'; L = 'Gathering (Native Frame Gen Engine)'; K = 'toggle'; On = '2'; Off = ''; D = 'Each stretch of game memory gets one continuous backing; pages move into place as the game maps them, aliased ones too.'; M = 'Measured: 8.3 -> 12.5 FPS (card 99 -> 67 ms a frame)'; MC = 'Good' },  @{ N = 'VICTORY_FRAME_GEN'; L = 'Frame generation (Native Frame Gen Engine)'; K = 'toggle'; On = '1'; Off = ''; D = 'A made frame between every two real ones, the interface laid over unwarped. Adds half a frame of delay; below ~20 real FPS motion is too large to follow cleanly.'; M = 'Measured: ~24 shown from ~12 real (costs ~1 real FPS), HUD sharp, paced evenly'; MC = 'Warn' },
  @{ N = 'VICTORY_ROOT_CBV_GPU'; L = 'GPU-side constants'; K = 'toggle'; On = '1'; Off = ''; D = 'Draw constants the GPU itself wrote are read from the GPU copy, not copied by the CPU (removes the last forced waits).'; M = 'Measured: CPU waits for the GPU gone; on in every tier'; MC = 'Good' },
  @{ N = 'VICTORY_HEAT_PLACE'; L = 'Heat map placement'; K = 'toggle'; On = '1'; Off = ''; D = 'Counts how often each piece of game memory is read and written; read-mostly memory gets a copy on the card, cold and write-mostly memory stays off it.'; M = 'Off: costs ~0.5 FPS on a 4 GB card, no room to place (fit-a/c runs, Dec 2)'; MC = 'Warn' },
  @{ N = 'VICTORY_HEAT_KEEP'; L = 'Keep learned scores'; K = 'toggle'; On = '1'; Off = ''; D = 'Saves those counts by content when the game closes and starts from them next time.'; M = 'Works (~20% of pages matched next session); off with the heat map'; MC = 'Muted' },
  @{ N = 'VICTORY_OPERATIVE'; L = 'Operative Engine'; K = 'toggle'; On = 'act'; Off = ''; D = 'Learns which heavy data runs best on the card, remembers it for next time, and checks unchanging textures less often.'; M = 'Measured: 13.3-13.5 on, 13.1-13.3 off; not a proven gain'; MC = 'Muted' },
  @{ N = 'VICTORY_SPARSE_WINDOWS'; L = 'Memory saver'; K = 'toggle'; On = '1'; Off = ''; D = 'Game memory the card reads from the PC only gets real memory for the 64 KB pieces that hold something; empty ones take none.'; M = 'Measured: 0.35-0.55 GB less shared memory, same FPS; one of six runs stopped early, cause unknown'; MC = 'Warn' },
  @{ N = 'VICTORY_CARD_FIT'; L = 'Card fit by heat'; K = 'toggle'; On = '1'; Off = ''; D = 'Turns the heat map on and keeps the card''s memory by it: hot copies and the pool mirror get high residency priority, idle render targets and cold copies low, and cold copies leave the card when it is over budget.'; M = 'No gain on a 4 GB card: the card is busy, not short of memory'; MC = 'Warn' },
  @{ N = 'VICTORY_WINDOW_REUSE'; L = 'Window reuse'; K = 'toggle'; On = '1'; Off = ''; D = 'The same game memory is not copied twice under two names.'; M = 'Measured: +15% while the PC was paging'; MC = 'Good' },
  @{ N = 'VICTORY_COMPUTE_QUEUE'; L = 'Compute queue (0-3)'; K = 'number'; D = 'Runs the game''s compute work on a second GPU queue. 1 same order, 2 free endings, 3 GPU-side waits.'; M = 'Experimental: no gain until forced waits are gone'; MC = 'Warn' },
  @{ N = 'VICTORY_SUBMIT_FRAMES'; L = 'Frames ahead (1-2)'; K = 'number'; D = 'Lets the game prepare the next frame while the GPU draws this one (2, with a queue of 128).'; M = 'With the pool mirror: 10.8-11.9 -> 12.1-12.7 FPS'; MC = 'Good' },
  @{ N = 'VICTORY_POOL_MIRROR'; L = 'Pool mirror (Native Frame Gen Engine)'; K = 'number'; D = 'The game''s big GPU pool (MiB: 1277 Series S, 2199 Series X) kept in graphics memory; only what the CPU changes is sent, once per submission.'; M = 'Measured: card 67 -> 56 ms, CPU 63 -> 46 ms a frame'; MC = 'Good' },
  @{ N = 'VICTORY_CARD_AWAKE'; L = 'Keep GPU awake'; K = 'toggle'; On = '1'; Off = '0'; D = 'A tiny endless GPU job keeps the clocks up between submissions. On a laptop it shares the power budget with the CPU.'; M = 'Worth re-testing on this laptop'; MC = 'Muted' },
  @{ N = 'VICTORY_PIN_MB'; L = 'Pin hot memory (MB)'; K = 'number'; D = 'Locks the most-used copies in RAM so they never go to disk. Takes RAM from everything else.'; M = 'Helped while paging; re-measure'; MC = 'Muted' },
  @{ N = 'VICTORY_WIDE_THREADS'; L = 'Copy threads'; K = 'number'; D = 'Threads that bring the GPU copies up to date. This CPU has 8 cores / 16 threads, shared with everything else.'; M = 'Set to 12; 8 may lose nothing'; MC = 'Muted' },
  @{ N = 'VICTORY_RENDER_SCALE'; L = 'Render scale'; K = 'number'; D = 'Share of the output size the game renders at. Most GPU work here does not scale with it.'; M = '0.6 -> 0.5 saved 6 ms; 0.4 is much slower'; MC = 'Muted' },
  @{ N = 'VICTORY_VRAM_BUDGET_MB'; L = 'VRAM budget (MB)'; K = 'number'; D = 'How much of the 4 GB card the layer plans for.'; M = 'The clean card offers about 3,370 MB'; MC = 'Muted' },
  @{ N = 'VICTORY_DISPLAY_MODE'; L = 'Display mode'; K = 'text'; D = 'Output resolution the game sees.'; M = '1280x720 makes the game assert'; MC = 'Bad' }
)
$switchCard = New-Card 'MEASURED SWITCHES' 60
$switchRows = @{}
$y = 42
foreach ($s in $Switches) {
  $name = New-Lbl $s.L $F.Head $Pal.Text
  $name.Location = New-Object System.Drawing.Point(16, $y)
  $desc = New-Lbl $s.D $F.Small $Pal.Muted
  $desc.Location = New-Object System.Drawing.Point(16, ($y + 22)); $desc.MaximumSize = New-Object System.Drawing.Size(450, 0)
  $meas = New-Lbl $s.M $F.Small $Pal[$s.MC]
  $meas.Location = New-Object System.Drawing.Point(486, ($y + 4)); $meas.MaximumSize = New-Object System.Drawing.Size(230, 0)
  if ($s.K -eq 'toggle') {
    $ctl = New-Object System.Windows.Forms.CheckBox
    $ctl.Text = ''; $ctl.AutoSize = $true; $ctl.BackColor = $Pal.Card
  } else {
    $ctl = New-Field ''; $ctl.Width = 90
  }
  $ctl.Location = New-Object System.Drawing.Point(730, ($y + 2)); $ctl.Tag = $s
  $switchCard.Controls.AddRange([System.Windows.Forms.Control[]]@($name, $desc, $meas, $ctl))
  $switchRows[$s.N] = $ctl
  $y += 58
}
$switchCard.Height = $y + 10

$gridCard = New-Card 'ALL VARIABLES' 420
$gridHint = New-Lbl 'Type in Override to change a profile default; clear it to go back. Add new variables on the last row.' $F.Small $Pal.Muted
$gridHint.Location = New-Object System.Drawing.Point(140, 14)
$gridCard.Controls.Add($gridHint)
$grid = New-Object System.Windows.Forms.DataGridView
$grid.Dock = 'Fill'; $grid.BackgroundColor = $Pal.Field; $grid.BorderStyle = 'None'; $grid.GridColor = $Pal.Edge
$grid.EnableHeadersVisualStyles = $false; $grid.RowHeadersVisible = $false; $grid.AllowUserToAddRows = $true
$grid.AutoSizeColumnsMode = 'Fill'; $grid.SelectionMode = 'CellSelect'
$grid.ColumnHeadersDefaultCellStyle.BackColor = $Pal.Card; $grid.ColumnHeadersDefaultCellStyle.ForeColor = $Pal.Accent
$grid.DefaultCellStyle.BackColor = $Pal.Field; $grid.DefaultCellStyle.ForeColor = $Pal.Text
$grid.DefaultCellStyle.SelectionBackColor = $Pal.AccentDark; $grid.DefaultCellStyle.SelectionForeColor = $Pal.Text
foreach ($col in @(@('Variable', 34, $false), @('Profile default', 33, $true), @('Override', 33, $false))) {
  $c = New-Object System.Windows.Forms.DataGridViewTextBoxColumn
  $c.HeaderText = $col[0]; $c.FillWeight = $col[1]; $c.ReadOnly = $col[2]
  [void]$grid.Columns.Add($c)
}
$grid.Columns[1].DefaultCellStyle.ForeColor = $Pal.Muted
$gridCard.Controls.Add($grid); $grid.BringToFront()

Add-Stack $tuning @($switchCard, (New-Gap), $gridCard)

# ---------------------------------------------------------------------------
# Benchmarks
# ---------------------------------------------------------------------------

$bench = $pages['Benchmarks']
$benchCard = New-Card 'BENCHMARK HISTORY' 430
$hist = New-Object System.Windows.Forms.DataGridView
$hist.Dock = 'Fill'; $hist.BackgroundColor = $Pal.Field; $hist.BorderStyle = 'None'; $hist.GridColor = $Pal.Edge
$hist.EnableHeadersVisualStyles = $false; $hist.RowHeadersVisible = $false; $hist.ReadOnly = $true; $hist.AllowUserToAddRows = $false
$hist.AutoSizeColumnsMode = 'Fill'; $hist.SelectionMode = 'FullRowSelect'
$hist.ColumnHeadersDefaultCellStyle.BackColor = $Pal.Card; $hist.ColumnHeadersDefaultCellStyle.ForeColor = $Pal.Accent
$hist.DefaultCellStyle.BackColor = $Pal.Field; $hist.DefaultCellStyle.ForeColor = $Pal.Text
$hist.DefaultCellStyle.SelectionBackColor = $Pal.AccentDark
foreach ($h in @('When', 'Run', 'FPS', 'Worst 10%', 'Frame ms', 'Prep ms', 'GPU ms', 'Copied MB')) {
  [void]$hist.Columns.Add($h, $h)
}
$hist.Columns[1].FillWeight = 160
$benchCard.Controls.Add($hist); $hist.BringToFront()

$runCard = New-Card 'UNATTENDED RUN' 112
$benchLabel = New-Field 'my-run'; $benchLabel.Width = 180; $benchLabel.Location = New-Object System.Drawing.Point(16, 50)
$benchRun = New-Btn 'Run 7-minute benchmark' $Pal.AccentDark
$benchRun.Location = New-Object System.Drawing.Point(210, 46)
$benchHint = New-Lbl 'Starts the game with the settings above, presses Enter into the world, measures, closes it and adds a row here.' $F.Small $Pal.Muted
$benchHint.Location = New-Object System.Drawing.Point(16, 84)
$runCard.Controls.AddRange([System.Windows.Forms.Control[]]@($benchLabel, $benchRun, $benchHint))

Add-Stack $bench @($runCard, (New-Gap), $benchCard)

function Load-History {
  $hist.Rows.Clear()
  if (-not (Test-Path -LiteralPath $History)) { return }
  $rows = @(Import-Csv -LiteralPath $History)
  [array]::Reverse($rows)
  $best = ($rows | Where-Object { $_.fps_median } | ForEach-Object { [double]$_.fps_median } | Measure-Object -Maximum).Maximum
  foreach ($r in ($rows | Select-Object -First 40)) {
    $i = $hist.Rows.Add($r.when, $r.label, $r.fps_median, $r.fps_p10, $r.ms_median, $r.prep_ms, $r.gpu_ms, $r.copy_mb)
    $hist.Rows[$i].Cells[1].ToolTipText = [string]$r.switches
    if ($r.fps_median -and [double]$r.fps_median -eq $best) { $hist.Rows[$i].DefaultCellStyle.ForeColor = $Pal.Good }
  }
}

# ---------------------------------------------------------------------------
# Tools
# ---------------------------------------------------------------------------

$tools = $pages['Tools']
$toolCard = New-Card 'TOOLS' 130
$tShaders = New-Btn 'Precompile shaders'
$tInspect = New-Btn 'Inspect executable'
$tConfig = New-Btn 'Show resolved config'
$tSettings = New-Btn 'Settings folder'
$tLogs = New-Btn 'Logs folder'
$tDocs = New-Btn 'System map (docs)'
$tCopy = New-Btn 'Copy launch script'
$flow = New-Object System.Windows.Forms.FlowLayoutPanel
$flow.Location = New-Object System.Drawing.Point(16, 44); $flow.Size = New-Object System.Drawing.Size(900, 76); $flow.BackColor = $Pal.Card
$flow.Controls.AddRange([System.Windows.Forms.Control[]]@($tShaders, $tInspect, $tConfig, $tSettings, $tLogs, $tDocs, $tCopy, $captureButton))
$toolCard.Controls.Add($flow)
$previewCard = New-Card 'LAUNCH SCRIPT PREVIEW' 400
$preview = New-Object System.Windows.Forms.TextBox
$preview.Multiline = $true; $preview.ReadOnly = $true; $preview.ScrollBars = 'Both'; $preview.WordWrap = $false
$preview.Dock = 'Fill'; $preview.Font = $F.Mono; $preview.BackColor = $Pal.Field; $preview.ForeColor = $Pal.Text; $preview.BorderStyle = 'None'
$previewCard.Controls.Add($preview); $preview.BringToFront()
Add-Stack $tools @($toolCard, (New-Gap), $runnerCard, (New-Gap), $modeCard, (New-Gap), $previewCard)

# ---------------------------------------------------------------------------
# Behaviour
# ---------------------------------------------------------------------------

$script:loading = $false

function Fill-Switches {
  $script:loading = $true
  $defaults = Get-ProfileDefaults ([string]$profileBox.SelectedItem)
  foreach ($k in $switchRows.Keys) {
    $ctl = $switchRows[$k]; $s = $ctl.Tag
    $v = if ($state.overrides.ContainsKey($k)) { $state.overrides[$k] } elseif ($defaults.Contains($k)) { $defaults[$k] } else { '' }
    if ($s.K -eq 'toggle') { $ctl.Checked = ($v -ne '' -and $v -ne '0') } else { $ctl.Text = $v }
  }
  $script:loading = $false
}

function Fill-Grid {
  $script:loading = $true
  $defaults = Get-ProfileDefaults ([string]$profileBox.SelectedItem)
  $grid.Rows.Clear()
  $names = @($defaults.Keys) + @($state.overrides.Keys | Where-Object { -not $defaults.Contains($_) } | Sort-Object)
  foreach ($n in $names) {
    $d = if ($defaults.Contains($n)) { $defaults[$n] } else { '' }
    $v = if ($state.overrides.ContainsKey($n)) { $state.overrides[$n] } else { '' }
    $i = $grid.Rows.Add($n, $d, $v)
    if ($defaults.Contains($n)) { $grid.Rows[$i].Cells[0].ReadOnly = $true }
    if ($v -ne '') { $grid.Rows[$i].Cells[2].Style.ForeColor = $Pal.Accent }
  }
  $script:loading = $false
}

# A switch changed: its override follows (or goes, back to the profile default).
function Set-FromSwitch($ctl) {
  if ($script:loading) { return }
  $s = $ctl.Tag
  $defaults = Get-ProfileDefaults ([string]$profileBox.SelectedItem)
  $v = if ($s.K -eq 'toggle') { if ($ctl.Checked) { $s.On } else { $s.Off } } else { $ctl.Text.Trim() }
  $d = if ($defaults.Contains($s.N)) { $defaults[$s.N] } else { '' }
  if ($v -eq $d -or ($v -eq '' -and $s.K -ne 'toggle')) { [void]$state.overrides.Remove($s.N) } else { $state.overrides[$s.N] = $v }
  Fill-Grid; Update-Preview
  Say "$($s.L): $(if ($state.overrides.ContainsKey($s.N)) { $state.overrides[$s.N] } else { 'profile default' })"
}

function Sync-State {
  $state.gameExe = $exeBox.Text.Trim().Trim('"')
  $state.runner = $runnerBox.Text.Trim().Trim('"')
  $state.action = [string]$actionBox.SelectedItem
  $state.profile = [string]$profileBox.SelectedItem
  $state.console = [string]$consoleBox.SelectedItem
  $state.titleArgs = $argsBox.Text
  $o = @{}
  foreach ($row in $grid.Rows) {
    if ($row.IsNewRow) { continue }
    $n = [string]$row.Cells[0].Value; $v = [string]$row.Cells[2].Value
    if ($n.Trim() -and $v -ne '') { $o[$n.Trim()] = $v }
  }
  $state.overrides = $o
}

function Update-Preview {
  if ($script:loading) { return }
  Sync-State
  try {
    $r = New-LaunchScript $state
    if ($r.Problems) {
      $preview.Text = ($r.Problems | ForEach-Object { "PROBLEM: $_" }) -join "`r`n"
      $script:playProblem = $r.Problems[0]; $playButton.BackColor = $Pal.Edge
      Say $r.Problems[0] $Pal.Bad
    } else {
      $preview.Text = $r.Script
      $script:playProblem = $null; $playButton.BackColor = $Pal.Accent
    }
  } catch { Say $_.Exception.Message $Pal.Bad; $script:playProblem = $_.Exception.Message }
}

function Start-Tool([int]$action) {
  Sync-State
  $s2 = [ordered]@{}; foreach ($k in $state.Keys) { $s2[$k] = $state[$k] }
  $s2.action = $Actions[$action]
  $r = New-LaunchScript $s2
  if ($r.Problems) { Say $r.Problems[0] $Pal.Bad; return }
  Start-Script $r.Script (Join-Path $DataDir 'tool.cmd')
  Say "Started: $($Actions[$action])" $Pal.Good
}

$exeBrowse.Add_Click({
  $d = New-Object System.Windows.Forms.OpenFileDialog
  $d.Title = 'Choose the title executable'; $d.Filter = 'Executables (*.exe)|*.exe|All files (*.*)|*.*'
  if ($d.ShowDialog($form) -eq 'OK') { $exeBox.Text = $d.FileName; Update-Preview }
})
$runnerBrowse.Add_Click({
  $d = New-Object System.Windows.Forms.OpenFileDialog
  $d.Title = 'Choose victory.exe'; $d.Filter = 'victory.exe|victory*.exe|Executables (*.exe)|*.exe'; $d.InitialDirectory = $Repo
  if ($d.ShowDialog($form) -eq 'OK') { $runnerBox.Text = $d.FileName; Update-Preview }
})
$buildButton.Add_Click({
  $text = "@echo off`r`ntitle VIctory LITE Steel - build`r`ncd /d `"$Repo`"`r`ncargo build --release --locked -p victory`r`necho.`r`necho Build finished with exit code %errorlevel%.`r`npause`r`n"
  Start-Script $text (Join-Path $DataDir 'build.cmd')
  Say 'Build started in a new window.' $Pal.Good
})
# Windows 10's own Direct3D 12 is too old for the translated shaders (root
# signature flags c00 refused). Microsoft's newer runtime beside victory.exe
# fixes that; it is fetched only if the player says yes.
function Test-NeedsD3D12([string]$runner, [int]$build) {
  if ($build -ge 22000 -or -not $runner) { return $false }
  return -not (Test-Path -LiteralPath (Join-Path (Split-Path -Parent $runner) 'D3D12\D3D12Core.dll'))
}
function Confirm-D3D12([string]$runner) {
  if (-not (Test-NeedsD3D12 $runner ([Environment]::OSVersion.Version.Build))) { return $true }
  $q = "Windows 10's own Direct3D is too old for this game, and it will likely crash at the start.`r`n`r`nDownload Microsoft's newer Direct3D file now? (D3D12Core.dll, about 22 MB, from nuget.org. It is checked against Microsoft's signature and only goes in this folder. Microsoft's licence is saved beside it.)`r`n`r`nYes: download, then play.  No: play without it.  Cancel: go back."
  $a = [System.Windows.Forms.MessageBox]::Show($q, 'VIctory LITE Steel', 'YesNoCancel', 'Question')
  if ($a -eq 'Cancel') { return $false }
  if ($a -eq 'No') { return $true }
  $to = Join-Path (Split-Path -Parent $runner) 'D3D12'
  $g = Start-Process powershell.exe -ArgumentList ('-NoProfile -ExecutionPolicy Bypass -File "{0}" -To "{1}"' -f (Join-Path $PSScriptRoot 'get-d3d12.ps1'), $to) -Wait -PassThru
  if ($g.ExitCode -ne 0 -or (Test-NeedsD3D12 $runner ([Environment]::OSVersion.Version.Build))) { Say 'The Direct3D file could not be downloaded. Check your connection and press PLAY again.' $Pal.Bad; return $false }
  return $true
}
$playButton.Add_Click({
  # No game file yet: ask for it here instead of failing.
  if (-not $exeBox.Text.Trim() -or -not (Test-Path -LiteralPath $exeBox.Text.Trim())) {
    $d = New-Object System.Windows.Forms.OpenFileDialog
    $d.Title = 'Choose your game executable (game_scarlett_master.exe from your own dump)'
    $d.Filter = 'Game executable (*.exe)|*.exe|All files (*.*)|*.*'
    if ($d.ShowDialog($form) -ne 'OK') { Say 'Pick your game executable first (Step 1).' $Pal.Warn; return }
    $exeBox.Text = $d.FileName
  }
  Update-Preview
  if ($script:playProblem) { Say $script:playProblem $Pal.Bad; return }
  if (-not (Confirm-D3D12 $runnerBox.Text.Trim())) { return }
  Sync-State
  $s2 = [ordered]@{}; foreach ($k in $state.Keys) { $s2[$k] = $state[$k] }
  $s2.action = $Actions[0]
  $r = New-LaunchScript $s2
  if ($state.gameExe) {
    $state.recent = @(@($state.gameExe) + @($state.recent | Where-Object { $_ -and $_ -ne $state.gameExe }) | Select-Object -First 10)
  }
  Save-Settings $state
  Start-Script $r.Script $LastRun
  Say "Started the game. Script kept in $LastRun" $Pal.Good
})
$captureButton.Add_Click({
  Sync-State
  $folder = if ($state.overrides.ContainsKey('VICTORY_RECORD')) { [string]$state.overrides['VICTORY_RECORD'] } else { '' }
  if (-not $folder) { Say 'Set VICTORY_RECORD to a capture folder (diagnostics build) first.' $Pal.Warn; return }
  if (-not (Test-Path -LiteralPath $folder)) { New-Item -ItemType Directory -Force -Path $folder | Out-Null }
  Set-Content -LiteralPath (Join-Path $folder 'go') -Value (Get-Date -Format o) -Encoding ASCII
  Say "Capture asked for: it lands in $folder" $Pal.Good
})
$checkRefresh.Add_Click({ Update-Check; Say 'System check done.' })
foreach ($b in $tierButtons.Values) { $b.Add_Click({ param($s) Set-Tier ([string]$s.Tag) }) }
$benchRun.Add_Click({
  Sync-State; Save-Settings $state
  $label = ($benchLabel.Text.Trim() -replace '[^\w-]', '-')
  if (-not $label) { $label = 'my-run' }
  $script = Join-Path $PSScriptRoot 'auto-bench.ps1'
  $text = "@echo off`r`ntitle VIctory LITE Steel - benchmark $label`r`npowershell -NoProfile -ExecutionPolicy Bypass -File `"$script`" -Label $label -Seconds 420 -Skip 0 -Window 400`r`npause`r`n"
  Start-Script $text (Join-Path $DataDir 'bench.cmd')
  Say "Benchmark '$label' started: about 7 minutes. Its row appears here when it ends." $Pal.Good
})
$tShaders.Add_Click({ Start-Tool 1 })
$tInspect.Add_Click({ Start-Tool 2 })
$tConfig.Add_Click({ Start-Tool 3 })
$tSettings.Add_Click({ if (-not (Test-Path $DataDir)) { New-Item -ItemType Directory -Force $DataDir | Out-Null }; Start-Process explorer.exe $DataDir })
$tLogs.Add_Click({ if (Test-Path $LogDir) { Start-Process explorer.exe $LogDir } else { Say "No logs folder at $LogDir" $Pal.Warn } })
$tDocs.Add_Click({ $d = Join-Path $Repo 'docs\system-map.md'; if (Test-Path $d) { Start-Process $d } })
$tCopy.Add_Click({ Update-Preview; if ($preview.Text) { [System.Windows.Forms.Clipboard]::SetText($preview.Text); Say 'Launch script copied.' $Pal.Good } })

foreach ($ctl in $switchRows.Values) {
  if ($ctl -is [System.Windows.Forms.CheckBox]) { $ctl.Add_CheckedChanged({ param($s) Set-FromSwitch $s }) }
  else { $ctl.Add_Leave({ param($s) Set-FromSwitch $s }) }
}
$exeBox.Add_TextChanged({ Update-Preview })
$runnerBox.Add_TextChanged({ Update-Preview })
$argsBox.Add_TextChanged({ Update-Preview })
$actionBox.Add_SelectedIndexChanged({ Update-Preview })
$consoleBox.Add_SelectedIndexChanged({ Update-Preview })
$profileBox.Add_SelectedIndexChanged({ Sync-State; Fill-Grid; Fill-Switches; Update-Preview })
$grid.Add_CellEndEdit({ Sync-State; Fill-Switches; Update-Preview })
$grid.Add_UserDeletedRow({ Sync-State; Fill-Switches; Update-Preview })

# Settings written outside this window are read again when it gets focus.
$form.Add_Activated({
  if ((Get-SettingsStamp) -ne $script:settingsStamp) {
    $script:state = Get-Settings
    $script:settingsStamp = Get-SettingsStamp
    $script:loading = $true
    $exeBox.Text = $state.gameExe; $runnerBox.Text = $state.runner; $argsBox.Text = $state.titleArgs
    if ($actionBox.Items.Contains($state.action)) { $actionBox.SelectedItem = $state.action }
    if ($profileBox.Items.Contains($state.profile)) { $profileBox.SelectedItem = $state.profile }
    if ($consoleBox.Items.Contains($state.console)) { $consoleBox.SelectedItem = $state.console }
    $script:loading = $false
    Fill-Grid; Fill-Switches; Update-Preview
    Say 'Settings changed outside this window: reloaded.'
  }
})
$form.Add_FormClosing({ if ((Get-SettingsStamp) -eq $script:settingsStamp) { Sync-State; Save-Settings $state } })

Fill-Grid; Fill-Switches; Update-Preview; Update-Check
# The tier picked before; the first time, the one suggested for this PC,
# applied. A tier saved by an older launcher is applied again once, so its
# settings are this version's.
$hw = Get-Hardware
$suggested = Get-SuggestedTier $hw
$nvAbout = if ($hw.Nvidia -and $hw.Nvidia.Cap -gt 0) { " (NVIDIA, generation $($hw.Nvidia.Cap)$(if ($hw.Nvidia.Watts) { ", $($hw.Nvidia.Watts) W" }))" } else { '' }
$tierDetected.Text = "Detected: $($hw.Gpu)$nvAbout, $($hw.Vram) GB graphics memory, $($hw.Ram) GB RAM.  Suggested: $suggested"
$savedTier = ''; $savedVersion = 0
try {
  if (Test-Path -LiteralPath $SteelFile) {
    $saved = Get-Content -LiteralPath $SteelFile -Raw | ConvertFrom-Json
    $savedTier = [string]$saved.tier
    if ($saved.version) { $savedVersion = [int]$saved.version }
  }
} catch {}
if (-not $Tiers.Contains($savedTier)) {
  Set-Tier $suggested
  Say "First start: $suggested settings applied for this PC ($($hw.Vram) GB graphics memory). Pick another tier above if it does not fit." $Pal.Good
} elseif ($savedVersion -lt $TierVersion) {
  Set-Tier $savedTier
  Say "$savedTier settings updated to this version's (new memory and CPU savings are on)." $Pal.Good
} else {
  Show-Tier $savedTier
}
if (-not $pages.Contains($Page)) { $Page = 'Play' }
Show-Page $Page
$form.Add_Shown({ Show-Page $Page })
if ($Snapshot) {
  # After the first layout and paint: a timer, so the snapshot never runs
  # inside the Shown event itself.
  $snapTimer = New-Object System.Windows.Forms.Timer
  $snapTimer.Interval = 800
  $snapTimer.Add_Tick({
    $snapTimer.Stop()
    try {
      $bmp = New-Object System.Drawing.Bitmap($form.ClientSize.Width, $form.ClientSize.Height)
      $form.DrawToBitmap($bmp, (New-Object System.Drawing.Rectangle(0, 0, $form.ClientSize.Width, $form.ClientSize.Height)))
      $bmp.Save($Snapshot, [System.Drawing.Imaging.ImageFormat]::Png)
    } catch {
      Add-Content -LiteralPath (Join-Path $env:LOCALAPPDATA 'VIctory\steel-errors.log') -Value ("{0}  snapshot: {1}" -f (Get-Date -Format o), $_.Exception.ToString())
    } finally { $form.Close() }
  })
  $form.Add_Shown({ $snapTimer.Start() })
}
if ($Check) { Write-Output "CHECK OK: tier $suggested ($($hw.Gpu), $($hw.Vram) GB graphics memory, $($hw.Ram) GB RAM); runner $($state.runner)"; exit 0 }
[void]$form.ShowDialog()
