<#
.SYNOPSIS
  Browse-panels spike (plan 4c, Task 0): builds browse_panels_spike.exe, runs S0.1 to S0.4 and
  S0.5's offscreen self-test on the offscreen platform, and writes results/checks.json beside one
  raw folder per run (results/run-<stamp>/). docs/spikes/13-browse-panels.md §3 describes each check.
  With -Drag it runs S0.5 instead: a real window, so only under the hands-off pop-up.

.DESCRIPTION
  Every check is one process of the spike's program, started with a time limit and its whole
  process tree stopped in `finally`, so nothing outlives the script. Offscreen checks run from
  apps/lil-ui-kit/tests with QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json (a drive
  letter in the configfile path would break the platform argument). The 10,000 thumbnails go to
  lil-spike13\thumbs under the system temporary folder and are removed at the end unless
  -KeepThumbs. Raw output stays local (spikes/README.md rule 3).

  -Drag (S0.5) refuses to run when QT_QPA_PLATFORM is set and prints how long it needs. It shows the
  hands-off pop-up itself (tools/sandbox/hands-off.ps1: 10 s of warning, then a countdown) and
  sends no input at all if the pop-up is not on screen within 30 s. Then it shows only the spike's
  own window, moves the mouse itself (no person needed) and stops at 60 s at the latest. The program
  gets the pop-up's state file (it refuses to drag unless <file>.shown exists) and this script's
  process id (it ends itself, releasing its own press, if this script is gone). Only if the program
  had to be stopped from outside does the script release the left button if it reads down; then it
  marks the pop-up done. Its JSON
  goes to results/run-<stamp>/s05-drag.json; it prints "S0.5 RESULT:" lines. Every run sets
  QML_DISABLE_DISK_CACHE=1, so no QML cache is written.

.PARAMETER Only
  Run only these: S0.1, S0.2, S0.3, S0.4, S0.5self (comma-separated). Default: all five.
.PARAMETER NoBuild
  Use the program already built.
.PARAMETER Drag
  Run S0.5's drag (a real window; the script shows tools/sandbox/hands-off.ps1's pop-up first).
.PARAMETER Runs
  S0.1 and S0.3: timed runs (default 20).
.PARAMETER ScrollSeconds
  S0.2 and S0.3's memory part: how long the whole list takes to pass (default 60).
.PARAMETER Reuse
  S0.3: reuseItems (0 or 1). Default: S0.2's choice, from this run or results/checks.json.
.PARAMETER Cache
  S0.3: cacheBuffer screens (0 or 1). Default as -Reuse.
.PARAMETER KeepThumbs
  Leave the generated thumbnails in place (a later run reuses them).

.EXAMPLE
  pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1
.EXAMPLE
  pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -NoBuild -Drag
#>
param(
    [string[]]$Only = @(),
    [switch]$NoBuild,
    [switch]$Drag,
    [int]$Runs = 20,
    [int]$ScrollSeconds = 60,
    [string]$Reuse = '',
    [string]$Cache = '',
    [switch]$KeepThumbs
)
$ErrorActionPreference = 'Stop'
$Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })

$Root = $PSScriptRoot
$Repo = (Resolve-Path (Join-Path $Root '..\..')).Path
$BuildDir = Join-Path $Root 'build\cmake'
$Exe = Join-Path $BuildDir 'bin\browse_panels_spike.exe'
$Stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$Results = Join-Path $Root 'results'
$Raw = Join-Path $Results "run-$Stamp"
$ScreenDir = Join-Path $Repo 'apps\lil-ui-kit\tests'
$TempRoot = Join-Path ([IO.Path]::GetTempPath()) 'lil-spike13'
$Thumbs = Join-Path $TempRoot 'thumbs'

if ($Drag -and $env:QT_QPA_PLATFORM) {
    Write-Host "NOT RUN: QT_QPA_PLATFORM is set ('$($env:QT_QPA_PLATFORM)'); S0.5 needs the real platform. Unset it and run again."
    exit 2
}

. (Join-Path $Repo 'spikes\toolchain\env.ps1')
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '4' }
New-Item -ItemType Directory -Force $Raw | Out-Null

# A missing DLL is an exit code, never a dialog (inherited by every child).
Add-Type -Namespace BrowseSpike -Name Win -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint mode);
'@
[void][BrowseSpike.Win]::SetErrorMode(0x0001 -bor 0x8000)

if (-not $NoBuild) {
    Write-Host 'build: configure and build (a few minutes the first time)'
    & cmake -S $Root -B $BuildDir -G Ninja -DCMAKE_BUILD_TYPE=RelWithDebInfo 2>&1 | Out-File (Join-Path $Raw 'configure.log')
    if ($LASTEXITCODE) { Write-Host "build: configure failed (see $Raw\configure.log)"; exit 1 }
    & cmake --build $BuildDir -j 8 2>&1 | Out-File (Join-Path $Raw 'build.log')
    if ($LASTEXITCODE) { Write-Host "build: failed (see $Raw\build.log)"; exit 1 }
}
if (-not (Test-Path $Exe)) { Write-Host "NOT RUN: $Exe is missing (build first)"; exit 1 }

# One run of the program: its arguments, a time limit, the folder it starts in and whether it is
# offscreen. Returns the exit code (-1 when the limit was reached). The process tree is stopped in
# `finally` whatever happens.
function Invoke-Spike([string]$name, [string[]]$arguments, [int]$limitS, [bool]$offscreen) {
    $saved = @{ QT_QPA_PLATFORM = $env:QT_QPA_PLATFORM; QT_QPA_FONTDIR = $env:QT_QPA_FONTDIR; QML_DISABLE_DISK_CACHE = $env:QML_DISABLE_DISK_CACHE }
    # No QML disk cache, so nothing is written outside results/ and the temporary folder.
    $env:QML_DISABLE_DISK_CACHE = '1'
    if ($offscreen) {
        $env:QT_QPA_PLATFORM = 'offscreen:configfile=offscreen-screen.json'
        $env:QT_QPA_FONTDIR = Join-Path $env:WINDIR 'Fonts'
    }
    $p = $null
    try {
        $p = Start-Process -FilePath $Exe -ArgumentList $arguments -WorkingDirectory $ScreenDir -NoNewWindow -PassThru `
            -RedirectStandardOutput (Join-Path $Raw "$name.out.txt") -RedirectStandardError (Join-Path $Raw "$name.err.txt")
        $null = $p.Handle
        if (-not $p.WaitForExit($limitS * 1000)) {
            Write-Host "  $name reached its limit of $limitS s and was stopped"
            return -1
        }
        $p.WaitForExit()
        return $p.ExitCode
    } finally {
        if ($p -and -not $p.HasExited) { try { $p.Kill($true) } catch { } }
        $env:QT_QPA_PLATFORM = $saved.QT_QPA_PLATFORM
        $env:QT_QPA_FONTDIR = $saved.QT_QPA_FONTDIR
        $env:QML_DISABLE_DISK_CACHE = $saved.QML_DISABLE_DISK_CACHE
    }
}

function Read-Json([string]$path) {
    if (-not (Test-Path $path)) { return $null }
    try { return Get-Content $path -Raw | ConvertFrom-Json -Depth 30 } catch { return $null }
}
function Fmt($s) { if (-not $s) { return 'n/a' } ; '{0,5} {1,8:N2} {2,8:N2} {3,8:N2} {4,8:N2}' -f $s.n, $s.p50, $s.p95, $s.p99, $s.max }

# ---- S0.5: the drag (a real window) -----------------------------------------------------------
# The hands-off pop-up (tools/sandbox/hands-off.ps1), as `lil dev desktop-tests --host` starts it:
# Windows PowerShell 5.1, no console window (CREATE_NO_WINDOW), and the form never takes the focus.
# It closes when this script's process is gone, or at -CapSec.
function Start-HandsOffPopup([string]$StateFile) {
    foreach ($f in $StateFile, "$StateFile.shown", "$StateFile.error") { Remove-Item $f -ErrorAction SilentlyContinue }
    $psi = [Diagnostics.ProcessStartInfo]::new((Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'))
    foreach ($a in @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $Repo 'tools\sandbox\hands-off.ps1'),
                     '-What', "runs spike 13's drag check", '-WarnSec', '10', '-RunSec', '20', '-CapSec', '90',
                     '-StateFile', $StateFile, '-ParentPid', "$PID")) { $psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $null = $psi.Environment.Remove('PSModulePath')   # pwsh's module path would break 5.1's
    [Diagnostics.Process]::Start($psi)
}

# True once the pop-up is on screen (its <StateFile>.shown), within $TimeoutSec.
function Wait-HandsOffShown([string]$StateFile, $Popup, [int]$TimeoutSec = 30) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        if (Test-Path "$StateFile.shown") { return $true }
        if ((Test-Path "$StateFile.error") -or $Popup.HasExited) { return $false }
        Start-Sleep -Milliseconds 250
    }
    $false
}

# One left-button up, only if the button reads down: the run's own press, if the program was
# stopped from outside in the middle of a drag (the pop-up keeps hands off the mouse).
function Clear-LeftButton {
    Add-Type -Namespace BrowseSpike -Name Mouse -MemberDefinition @'
[DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vKey);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, System.UIntPtr extra);
'@
    if ([BrowseSpike.Mouse]::GetAsyncKeyState(0x01) -band 0x8000) {
        [BrowseSpike.Mouse]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)   # MOUSEEVENTF_LEFTUP
        Write-Host 'S0.5: the left button was still down after the program ended; released'
    }
}

if ($Drag) {
    $dragDir = Join-Path $TempRoot 'drag'
    $stateFile = Join-Path $Raw 's05-hands-off'
    $popup = $null
    $code = $null
    try {
        $null = & $Exe --mode gen-thumbs --thumbs $dragDir --count 1
        $file = Join-Path $dragDir '00000.png'
        Write-Host 'S0.5 drag: needs about 12 seconds after a 10 s hands-off warning (hard limit 60 s). It shows the hands-off pop-up, then one window of its own, and moves the mouse itself: 3 drags, retrieveData delays 0, 50 and 500 ms.'
        $popup = Start-HandsOffPopup $stateFile
        if (-not (Wait-HandsOffShown $stateFile $popup 30)) {
            $why = if (Test-Path "$stateFile.error") { (Get-Content "$stateFile.error" -Raw).Trim() } elseif ($popup.HasExited) { "it exited ($($popup.ExitCode))" } else { 'not on screen within 30 s' }
            Write-Host "S0.5 RESULT: INCOMPLETE (the hands-off pop-up did not show: $why; no input was sent)"
            exit 1
        }
        Start-Sleep -Seconds 10   # the pop-up's -WarnSec
        $out = Join-Path $Raw 's05-drag.json'
        $code = Invoke-Spike 's05-drag' @('--mode', 'drag', '--file', $file, '--delays', '0,50,500', '--limit', '50',
                                          '--state-file', $stateFile, '--parent-pid', "$PID",
                                          '--out', $out, '--log', (Join-Path $Raw 's05-drag.log')) 60 $false
        if ($code -eq 6) { Write-Host 'S0.5 RESULT: INCOMPLETE (the program refused: the pop-up''s state file was not found; no input was sent)'; exit 1 }
        $j = Read-Json $out
        if ($code -ne 0 -or -not $j) {
            Write-Host "S0.5 RESULT: INCOMPLETE (exit code $code; see $Raw)"
            exit 1
        }
        if ($j.answer.halted) {
            Write-Host "S0.5 RESULT: INCOMPLETE (the run stopped early: $($j.answer.halted); see $out)"
            exit 1
        }
        foreach ($d in $j.per_delay) {
            $ex = ($d.execs | ForEach-Object { '{0:N0} ms ({1}; longest late beat {2:N0} ms)' -f $_.ms, $_.action, $_.longest_late_beat_ms }) -join ', '
            $rt = ($d.retrievals | ForEach-Object { '{0:N1} ms{1}' -f $_.ms, $(if ($_.inside_exec) { ' inside exec' } else { '' }) }) -join ', '
            Write-Host ("  delay {0,3} ms: QDrag::exec {1}; retrieveData {2}; entered {3}; dropped {4}; watchdog stalls in exec [{5}], in retrieveData [{6}]" -f `
                $d.delay_ms, $ex, $rt, $d.entered, $d.dropped, ($d.watchdog_stalls_in_exec -join ', '), ($d.watchdog_stalls_in_retrieve -join ', '))
        }
        $a = $j.answer
        $oneExecEach = @($a.execs_per_drag | Where-Object { $_.execs -ne 1 }).Count -eq 0
        $yn = { param($v) if ($null -eq $v) { 'NO DATA' } elseif ($v) { 'YES' } else { 'NO' } }
        $zero = @($a.exec_at_delay_0)[0]
        Write-Host ("S0.5 RESULT: drags run {0}/3, drops received {1}/3, one QDrag::exec per drag: {2}" -f $a.drags_run, $a.drops_received, (& $yn $oneExecEach))
        Write-Host ("S0.5 RESULT: watchdog fired during QDrag::exec with no delay: {0}" -f (& $yn $a.watchdog_fires_during_exec_at_delay_0))
        Write-Host ("S0.5 RESULT: Qt timers blocked for most of QDrag::exec with no delay: {0}{1}" -f (& $yn $a.qt_timers_blocked_in_exec_at_delay_0),
            $(if ($zero) { ' (longest late beat {0:N0} ms in a {1:N0} ms QDrag::exec)' -f $zero.longest_late_beat_ms, $zero.ms } else { '' }))
        Write-Host ("S0.5 RESULT: watchdog fired during retrieveData: {0}" -f (($a.watchdog_fires_during_retrieve | ForEach-Object { '{0} ms {1}' -f $_.delay_ms, (& $yn $_.fired) }) -join ', '))
        Write-Host "S0.5 raw: $out"
        exit $(if ($a.drags_run -eq 3 -and $a.drops_received -eq 3 -and $oneExecEach) { 0 } else { 1 })
    } finally {
        # Invoke-Spike has already stopped the program's process tree. Only a program stopped from
        # outside (-1) can have left its own press down; on every other path it released it itself.
        if ($code -eq -1) { try { Clear-LeftButton } catch { Write-Host "S0.5: the left-button check failed: $_" } }
        if ($popup) { Set-Content -Path $stateFile -Value 'done' -ErrorAction SilentlyContinue }   # the pop-up shows Done
        if (-not $KeepThumbs) { Remove-Item -Recurse -Force $dragDir -ErrorAction SilentlyContinue }
    }
}

# ---- S0.1 to S0.4 (offscreen) -------------------------------------------------------------------
function Want([string]$id) { $Only.Count -eq 0 -or $Only -contains $id }
$checksPath = Join-Path $Results 'checks.json'
$checks = [ordered]@{}
$old = Read-Json $checksPath
if ($old) { foreach ($p in $old.PSObject.Properties) { $checks[$p.Name] = $p.Value } }
$started = Get-Date
function Save-Checks {
    $checks['generated'] = (Get-Date).ToString('o')
    $checks | ConvertTo-Json -Depth 30 | Set-Content -Encoding utf8 $checksPath
}

if ((Want 'S0.1') -or (Want 'S0.2') -or (Want 'S0.3')) {
    Write-Host 'thumbnails: 10,000 PNGs of 256 px (reused if already in place)'
    & $Exe --mode gen-thumbs --thumbs $Thumbs --count 10000 | Write-Host
    if ($LASTEXITCODE) { Write-Host 'NOT RUN: the thumbnails could not be made'; exit 1 }
}

$combos = foreach ($size in 96, 256) { foreach ($r in 1, 0) { foreach ($c in 0, 1) { [pscustomobject]@{ size = $size; reuse = $r; cache = $c } } } }
function Tag($k) { "{0}px-reuse{1}-cache{2}" -f $k.size, $k.reuse, $k.cache }

if (Want 'S0.1') {
    Write-Host "S0.1 first page: 8 settings x (1 untimed + $Runs timed runs)"
    $s01 = @()
    foreach ($k in $combos) {
        $tag = Tag $k
        $out = Join-Path $Raw "s01-$tag.json"
        $code = Invoke-Spike "s01-$tag" @('--mode', 'first-page', '--thumbs', $Thumbs, '--size', $k.size, '--reuse', $k.reuse,
                                         '--cache', $k.cache, '--runs', $Runs, '--out', $out, '--log', (Join-Path $Raw "s01-$tag.log")) 180 $true
        $j = Read-Json $out
        $s01 += [ordered]@{ tag = $tag; size = $k.size; reuse = $k.reuse; cache = $k.cache; exit = $code;
                            first_page_ms = $j.first_page_ms; pictures_shown_ms = $j.pictures_shown_ms; parse_200_rows_ms = ($j.parse_200_rows_ms | Select-Object n, p50, p95, p99, max);
                            warmup_ms = $j.warmup.ms; all_shown_ok = $j.all_shown_ok; page_bytes = $j.page_bytes; environment = $j.environment }
        Write-Host ("  {0,-22} first page n/p50/p95/p99/max {1}  pictures p95 {2:N1}  warm-up {3:N1}  parse p95 {4:N3}" -f $tag, (Fmt $j.first_page_ms), $j.pictures_shown_ms.p95, $j.warmup.ms, $j.parse_200_rows_ms.p95)
    }
    $checks['S0.1'] = $s01
    Save-Checks
}

if (Want 'S0.2') {
    Write-Host "S0.2 scroll: 8 settings, about $($ScrollSeconds + 10) s each"
    $s02 = @()
    foreach ($k in $combos) {
        $tag = Tag $k
        $out = Join-Path $Raw "s02-$tag.json"
        $code = Invoke-Spike "s02-$tag" @('--mode', 'scroll', '--thumbs', $Thumbs, '--size', $k.size, '--reuse', $k.reuse,
                                         '--cache', $k.cache, '--seconds', $ScrollSeconds, '--out', $out, '--log', (Join-Path $Raw "s02-$tag.log")) ($ScrollSeconds + 120) $true
        $j = Read-Json $out
        $lat = $j.load.lateness | Select-Object n, p50, p95, p99, max
        $fr = $j.load.frames | Select-Object n, p50, p95, p99, max
        $s02 += [ordered]@{ tag = $tag; size = $k.size; reuse = $k.reuse; cache = $k.cache; exit = $code;
                            lateness = $lat; frames = $fr;
                            sync = ($j.load.sync | Select-Object n, p50, p95, p99, max); render = ($j.load.render | Select-Object n, p50, p95, p99, max);
                            idle_lateness = ($j.idle.lateness | Select-Object n, p50, p95, p99, max);
                            idle_frames = ($j.idle.frames | Select-Object n, p50, p95, p99, max);
                            watchdog_stalls = $j.watchdog_stalls_during_scroll; late_beats_over_10ms = $j.late_beats_over_10ms;
                            seconds = $j.seconds; px_per_s = $j.px_per_s; assets_per_s = $j.assets_per_s; fetches = $j.fetches; loaded = $j.loaded;
                            page_parse_ms = ($j.page_parse_ms | Select-Object n, p50, p95, p99, max); delegates = $j.delegates;
                            mem_before = $j.mem_before; mem_after = $j.mem_after }
        Write-Host ("  {0,-22} lateness n/p50/p95/p99/max {1}  frames p99 {2:N1}  render p50/p99 {3:N1}/{4:N1}  watchdog {5}  created {6} reused {7}  {8:N0} px/s" -f `
            $tag, (Fmt $lat), $fr.p99, $j.load.render.p50, $j.load.render.p99, $j.watchdog_stalls_during_scroll, $j.delegates.created, $j.delegates.reused, $j.px_per_s)
    }
    $checks['S0.2'] = $s02
    # The choice: the (reuseItems, cacheBuffer) pair whose worse heartbeat p99 over the two tile
    # sizes is lowest; a tie goes to the lower worse frame-interval p99.
    $pairs = foreach ($r in 1, 0) { foreach ($c in 0, 1) {
        $rows = @($s02 | Where-Object { $_.reuse -eq $r -and $_.cache -eq $c })
        [pscustomobject]@{ reuse = $r; cache = $c;
                           worst_p99 = ($rows | ForEach-Object { $_.lateness.p99 } | Measure-Object -Maximum).Maximum;
                           worst_frames_p99 = ($rows | ForEach-Object { $_.frames.p99 } | Measure-Object -Maximum).Maximum }
    } }
    $best = $pairs | Sort-Object worst_p99, worst_frames_p99 | Select-Object -First 1
    $checks['S0.2_choice'] = [ordered]@{ reuse = $best.reuse; cache = $best.cache; worst_p99 = $best.worst_p99; pairs = $pairs }
    $checks['S0.2_stop_line_crossed'] = -not ($pairs | Where-Object { $_.worst_p99 -le 16 })
    Write-Host ("  chosen: reuseItems {0}, cacheBuffer {1} screen(s) (worse p99 over the sizes {2:N2} ms)" -f $best.reuse, $best.cache, $best.worst_p99)
    Save-Checks
}

if (Want 'S0.3') {
    if ($Reuse -eq '' -or $Cache -eq '') {
        $choice = $checks['S0.2_choice']
        if (-not $choice) { Write-Host 'NOT RUN: S0.3 needs S0.2''s choice (run S0.2 first, or pass -Reuse and -Cache)'; exit 1 }
        if ($Reuse -eq '') { $Reuse = [string]$choice.reuse }
        if ($Cache -eq '') { $Cache = [string]$choice.cache }
    }
    Write-Host "S0.3 thumbnails: reuseItems $Reuse, cacheBuffer $Cache screen(s); 200 in view, then memory at 256 and 96 px"
    $out = Join-Path $Raw 's03-thumbs.json'
    $code = Invoke-Spike 's03-thumbs' @('--mode', 'thumbs', '--thumbs', $Thumbs, '--size', '96', '--reuse', $Reuse, '--cache', $Cache,
                                        '--runs', $Runs, '--out', $out, '--log', (Join-Path $Raw 's03-thumbs.log')) 300 $true
    $j = Read-Json $out
    $s03 = [ordered]@{ reuse = $Reuse; cache = $Cache; exit = $code; pictures_shown_ms = $j.pictures_shown_ms; first_page_ms = $j.first_page_ms;
                       all_pictures_ok = $j.all_pictures_ok; backend_check = $j.backend_check; environment = $j.environment; memory = @() }
    Write-Host ("  200 in view: all pictures shown n/p50/p95/p99/max {0}; tiles {1}; backend check {2} (pixel {3}, expected {4}, API {5})" -f `
        (Fmt $j.pictures_shown_ms), $j.environment.in_view, $j.backend_check.matches, $j.backend_check.pixel, $j.backend_check.expected, $j.environment.graphics_api)
    foreach ($size in 256, 96) {
        $out = Join-Path $Raw "s03-memory-$size.json"
        $code = Invoke-Spike "s03-memory-$size" @('--mode', 'memory', '--thumbs', $Thumbs, '--size', $size, '--reuse', $Reuse, '--cache', $Cache,
                                                  '--seconds', $ScrollSeconds, '--out', $out, '--log', (Join-Path $Raw "s03-memory-$size.log")) ($ScrollSeconds + 120) $true
        $m = Read-Json $out
        $s03.memory += [ordered]@{ size = $size; exit = $code; before = $m.mem_before; after = $m.mem_after; after_pictures = $m.mem_after_pictures;
                                   after_5s = $m.mem_after_5s; after_gc = $m.mem_after_gc; lateness = ($m.load.lateness | Select-Object n, p50, p95, p99, max) }
        Write-Host ("  memory at {0} px: working set {1:N1} -> {2:N1} -> {3:N1} (5 s) -> {4:N1} MiB (GC); private {5:N1} -> {6:N1} MiB; peak {7:N1} MiB" -f `
            $size, $m.mem_before.working_set_mib, $m.mem_after_pictures.working_set_mib, $m.mem_after_5s.working_set_mib, $m.mem_after_gc.working_set_mib,
            $m.mem_before.private_mib, $m.mem_after_gc.private_mib, $m.mem_after_gc.peak_working_set_mib)
    }
    $checks['S0.3'] = $s03
    Save-Checks
}

if (Want 'S0.4') {
    $out = Join-Path $Raw 's04-keys.json'
    $code = Invoke-Spike 's04-keys' @('--mode', 'keys', '--out', $out, '--log', (Join-Path $Raw 's04-keys.log')) 60 $true
    $j = Read-Json $out
    $checks['S0.4'] = [ordered]@{ exit = $code; answer = $j.answer; rows = $j.rows; window_active = $j.window_active }
    foreach ($r in $j.rows) {
        Write-Host ("  focus {0,-11} key {1,-5} handler [{2}] other dock [{3}] field '{4}' button clicks {5} focus after {6}" -f `
            $r.focus, $r.key, ($r.handler_got -join ','), ($r.other_dock_got -join ','), $r.field_text, $r.button_clicks, $r.focus_after)
    }
    Save-Checks
}

if (Want 'S0.5self') {
    $file = Join-Path $Thumbs '00000.png'
    if (-not (Test-Path $file)) { $null = & $Exe --mode gen-thumbs --thumbs (Join-Path $TempRoot 'drag') --count 1; $file = Join-Path $TempRoot 'drag\00000.png' }
    $out = Join-Path $Raw 's05-selftest.json'
    # With this script as the live parent: the parent watch must not fire.
    $code = Invoke-Spike 's05-selftest' @('--mode', 'drag-selftest', '--file', $file, '--delays', '0,50,500', '--out', $out,
                                          '--parent-pid', "$PID", '--log', (Join-Path $Raw 's05-selftest.log')) 60 $true
    $j = Read-Json $out
    # The drag harness's guards that can run without input, all offscreen (so even a broken guard
    # sends nothing: the offscreen refusal and drive()'s own refusal stand behind them).
    $harness = @()
    $harness += [ordered]@{ name = 'parent watch: a live parent does not end the self-test'; ok = ($code -eq 0 -and $null -ne $j); got = "exit $code" }
    $gone = Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\cmd.exe') -ArgumentList '/c', 'exit 0' -NoNewWindow -PassThru -Wait
    # A 6 s retrieveData keeps the self-test running past the watch's 3 s before it ends the process.
    $t0 = Get-Date
    $c = Invoke-Spike 's05-parentgone' @('--mode', 'drag-selftest', '--file', $file, '--delays', '6000', '--parent-pid', "$($gone.Id)",
                                         '--out', (Join-Path $Raw 's05-parentgone.json'), '--log', (Join-Path $Raw 's05-parentgone.log')) 30 $true
    $secs = ((Get-Date) - $t0).TotalSeconds
    $err = (Get-Content (Join-Path $Raw 's05-parentgone.err.txt') -ErrorAction SilentlyContinue | Where-Object { $_ -like 'drag:*' }) -join ' '
    $harness += [ordered]@{ name = 'parent watch: a parent that has exited ends the program (exit 5)'; ok = ($c -eq 5 -and $err -match "script's process is gone");
                            got = ("exit {0} after {1:N1} s; '{2}'" -f $c, $secs, $err) }
    $state = Join-Path $Raw 's05-selftest-state'
    Remove-Item $state, "$state.shown" -ErrorAction SilentlyContinue
    foreach ($case in @(
            @{ name = 'drag refused without --state-file (exit 6)'; args = @(); want = 6; shown = $false },
            @{ name = 'drag refused when <state-file>.shown is missing (exit 6)'; args = @('--state-file', $state); want = 6; shown = $false },
            @{ name = 'with <state-file>.shown, drag still refused offscreen (exit 3)'; args = @('--state-file', $state); want = 3; shown = $true })) {
        if ($case.shown) { Set-Content -Path "$state.shown" -Value 'shown' }
        $c = Invoke-Spike 's05-refusal' (@('--mode', 'drag', '--file', $file) + $case.args) 30 $true
        $o = Get-Content (Join-Path $Raw 's05-refusal.out.txt') -Raw -ErrorAction SilentlyContinue
        $harness += [ordered]@{ name = $case.name; ok = ($c -eq $case.want); got = ("exit {0}; '{1}'" -f $c, "$o".Trim()) }
    }
    Remove-Item $state, "$state.shown" -ErrorAction SilentlyContinue
    $checks['S0.5self'] = [ordered]@{ exit = $code; answer = $j.answer; per_delay = $j.per_delay; ledger_check = $j.ledger_check; harness = $harness }
    Write-Host ("  S0.5 self-test (no drag): watchdog fired during retrieveData: {0}" -f (($j.answer.watchdog_fires_during_retrieve | ForEach-Object { '{0} ms {1}' -f $_.delay_ms, $_.fired }) -join ', '))
    Write-Host ("  S0.5 self-test: per-drive bookkeeping (one exec, one record, one step per drive) {0}/{1} cases pass" -f `
        @($j.ledger_check.cases | Where-Object { $_.ok }).Count, @($j.ledger_check.cases).Count)
    foreach ($c in @($j.ledger_check.cases | Where-Object { -not $_.ok })) { Write-Host ("    FAILED: {0}: got {1}" -f $c.name, ($c.got | ConvertTo-Json -Compress -Depth 5)) }
    Write-Host ("  S0.5 self-test: drag harness guards without input (parent watch, pop-up state file) {0}/{1} cases pass" -f `
        @($harness | Where-Object { $_.ok }).Count, $harness.Count)
    foreach ($c in $harness) { Write-Host ("    {0}: {1} ({2})" -f $(if ($c.ok) { 'ok' } else { 'FAILED' }), $c.name, $c.got) }
    Save-Checks
}

if (-not $KeepThumbs -and (Test-Path $TempRoot)) { Remove-Item -Recurse -Force $TempRoot }
Write-Host ("done in {0:N1} min; checks: {1}; raw: {2}" -f ((Get-Date) - $started).TotalMinutes, $checksPath, $Raw)
