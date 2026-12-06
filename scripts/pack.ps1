# Packs a release zip of VIctory LITE Steel, then unzips it into a fresh folder
# and checks that it starts there the way a new player's PC would see it.
#   scripts\pack.ps1 -Version v4
# Build first, with the C++ runtime built in (so no Visual C++ install is needed):
#   $env:RUSTFLAGS='-C target-feature=+crt-static'; $env:CARGO_TARGET_DIR='target\pack'
#   cargo build --release -p victory -p victory-profile
# The zip and the test folder go to target\dist. No game files are ever packed.
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$Build = 'target\pack\release'
)
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
$R = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $R $Build
$dist = Join-Path $R 'target\dist'
$name = "VIctory-LITE-Steel-$Version"
$top = Join-Path $dist $name
$eng = Join-Path $top 'engine'
$zip = Join-Path $dist "$name-windows-x64.zip"

function Fail([string]$why) { Write-Host "PACK FAILED: $why" -ForegroundColor Red; exit 1 }

# 1. The engine must not need Microsoft's Visual C++ runtime installed.
$exe = Join-Path $bin 'victory.exe'
if (-not (Test-Path $exe)) { Fail "no $exe (build it first, see the top of this script)" }
# (The import table itself: the names also appear as plain text, for the title's own imports.)
function Get-PeImports([string]$path) {
    $b = [IO.File]::ReadAllBytes($path)
    $pe = [BitConverter]::ToInt32($b, 0x3C)
    $opt = $pe + 24
    $nsec = [BitConverter]::ToUInt16($b, $pe + 6)
    $secs = $opt + [BitConverter]::ToUInt16($b, $pe + 20)
    $toOff = {
        param($rva)
        for ($i = 0; $i -lt $nsec; $i++) {
            $s = $secs + 40 * $i
            $va = [BitConverter]::ToUInt32($b, $s + 12); $vs = [BitConverter]::ToUInt32($b, $s + 8)
            if ($rva -ge $va -and $rva -lt $va + [Math]::Max($vs, 1)) { return $rva - $va + [BitConverter]::ToUInt32($b, $s + 20) }
        }
        throw "no section holds $rva"
    }
    $d = & $toOff ([BitConverter]::ToUInt32($b, $opt + 120))
    while (($nameRva = [BitConverter]::ToUInt32($b, $d + 12)) -ne 0) {
        $o = & $toOff $nameRva; $e = $o
        while ($b[$e] -ne 0) { $e++ }
        [Text.Encoding]::ASCII.GetString($b, $o, $e - $o)
        $d += 20
    }
}
# Every file the engine loads at start must come with Windows 10 and 11.
$windows = 'advapi32|bcrypt|bcryptprimitives|combase|d3dcompiler_47|dbghelp|dxgi|kernel32|ntdll|ole32|oleaut32|user32|winmm|xinput1_4|api-ms-win-core-.*'
foreach ($file in 'victory.exe', 'victory-profile.exe') {
    foreach ($dll in Get-PeImports (Join-Path $bin $file)) {
        if ($dll -notmatch "^($windows)\.dll$") { Fail "$file needs $dll, which Windows does not ship (Visual C++ runtime? build with RUSTFLAGS=-C target-feature=+crt-static)" }
    }
}

# 2. The folder: Steel.cmd, the README, LICENSE and a start note at the top,
#    everything else in engine\.
if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
New-Item -ItemType Directory -Force "$eng\launcher", "$eng\docs" | Out-Null
Copy-Item "$R\README.md", "$R\LICENSE" $top
Copy-Item "$bin\victory.exe", "$bin\victory-profile.exe", "$R\Play-4GB-VRAM.cmd", "$R\Play-VIctory.cmd" $eng
Copy-Item "$R\launcher\Steel.ps1", "$R\launcher\Launcher.ps1", "$R\launcher\get-d3d12.ps1", "$R\launcher\auto-bench.ps1",
    "$R\launcher\auto-bench-nvidia.ps1", "$R\launcher\bench-summary.ps1" "$eng\launcher"
Copy-Item "$R\docs\native-frame-gen-engine.md", "$R\docs\steel-architecture.md", "$R\docs\system-map.md",
    "$R\docs\BUILD-LEDGER.md", "$R\docs\asset-policy.md" "$eng\docs"

$commit = (& git -C $R rev-parse --short HEAD).Trim()
$crlf = "`r`n"
$cmd = @(
    '@echo off'
    'rem VIctory LITE Steel: the only file to double-click. Opens the launcher (engine\launcher\Steel.ps1).'
    'if not exist "%~dp0engine\launcher\Steel.ps1" ('
    '  echo.'
    '  echo  VIctory LITE Steel cannot find its files.'
    '  echo.'
    '  echo  Unzip the whole zip into a new folder first ^(right-click the zip, Extract All^),'
    '  echo  then double-click Steel.cmd inside that folder. Running it from inside the zip does not work.'
    '  echo.'
    '  pause'
    '  exit /b 1'
    ')'
    'rem Files from a downloaded zip are marked as from the internet; that mark is taken off this folder''s own files.'
    'powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "Get-ChildItem -LiteralPath ''%~dp0.'' -Recurse -File | Unblock-File" >nul 2>&1'
    'start "" powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0engine\launcher\Steel.ps1" %*'
) -join $crlf
[IO.File]::WriteAllText("$top\Steel.cmd", $cmd + $crlf)
$start = @(
    "VIctory LITE Steel $Version (commit $commit, packed $(Get-Date -Format 'yyyy-MM-dd'))"
    ''
    '1. Unzip this whole zip into a new, empty folder (right-click the zip, Extract All).'
    '2. Double-click Steel.cmd.'
    '3. Pick your own game_scarlett_master.exe, check the tier it picked for your PC, press PLAY.'
    ''
    'Nothing else to install: the engine carries its own runtime. On Windows 10, PLAY may offer'
    'Microsoft''s newer Direct3D file (about 22 MB) the first time.'
    'The first start builds shaders for a few minutes: low FPS and missing objects until then.'
    ''
    'No game files are included. You need your own legally obtained dump.'
    'Problems or results: https://github.com/Jayopur/VIctory-LITE-IRON/issues'
) -join $crlf
[IO.File]::WriteAllText("$top\START HERE.txt", $start + $crlf)

Compress-Archive -Path $top -DestinationPath $zip -CompressionLevel Optimal

# 3. Out of the box: unzip into a fresh folder and start the launcher there as
#    on a PC that never ran it (its own empty settings folder).
$fresh = Join-Path $dist 'fresh'
Expand-Archive -LiteralPath $zip -DestinationPath $fresh
$got = Join-Path $fresh $name
foreach ($f in 'Steel.cmd', 'START HERE.txt', 'README.md', 'LICENSE', 'engine\victory.exe', 'engine\launcher\Steel.ps1',
    'engine\launcher\Launcher.ps1', 'engine\launcher\get-d3d12.ps1', 'engine\Play-4GB-VRAM.cmd') {
    if (-not (Test-Path (Join-Path $got $f))) { Fail "the zip has no $f" }
}
$help = & (Join-Path $got 'engine\victory.exe') --help 2>&1 | Out-String
if ($LASTEXITCODE -ne 0 -or $help -notmatch 'Usage') { Fail "victory.exe did not start: $help" }
$appData = Join-Path $dist 'fresh-appdata'
New-Item -ItemType Directory -Force $appData | Out-Null
$saved = $env:LOCALAPPDATA
try {
    $env:LOCALAPPDATA = $appData
    $check = & powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -File (Join-Path $got 'engine\launcher\Steel.ps1') -Check 2>&1 | Out-String
} finally { $env:LOCALAPPDATA = $saved }
if ($check -notmatch 'CHECK OK') { Fail "the launcher did not start in the fresh folder: $check" }
$runner = Join-Path $got 'engine\victory.exe'
if ($check -notmatch [regex]::Escape($runner)) { Fail "the launcher did not pick the zip's own victory.exe: $check" }
$errors = Join-Path $appData 'VIctory\steel-errors.log'
if (Test-Path $errors) { Fail "the launcher wrote errors: $(Get-Content -Raw $errors)" }

Write-Host $check.Trim()
Get-ChildItem -Recurse -File $top | ForEach-Object { '{0,-60} {1,10:N0} KB' -f $_.FullName.Substring($top.Length + 1), ($_.Length / 1KB) }
'{0}  {1:N1} MB' -f $zip, ((Get-Item $zip).Length / 1MB)
(Get-FileHash $zip -Algorithm SHA256).Hash
Write-Host 'PACK OK' -ForegroundColor Green
