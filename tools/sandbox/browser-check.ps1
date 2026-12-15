<#
.SYNOPSIS
  The hands-off look at plan 4c's panels in the deployed lil-image, against a test-channel core:
    pwsh -NoProfile -File tools/sandbox/browser-check.ps1 [-DryRun]

.DESCRIPTION
  What only a real window can show (plan 4c, Task 29). The offscreen tests and grabs prove the rules;
  this saves grabs of the real window for the owner's look (taste only) and checks what the real
  platform decides: menus opened from the keyboard, focus after a popup or a window switch, and a held
  key when the window goes inactive.
  1. The hands-off pop-up (tools/sandbox/hands-off.ps1: 10 s of warning, then a countdown).
  2. A test channel under a new temporary root (LIL_CHANNEL=test-browsercheck, LIL_TEST_ROOT) and a
     fixture workspace made through `lil`: project "Harbor", asset "lantern" (one round of three takes),
     asset "buoy" (one take, signed off as a version) and a swatch "Tidepool". The pictures are made by
     this script. Then the deployed lil-image on that channel, started while a window of this script's
     holds the front and keeps it (LockSetForegroundWindow, as another program in front would): the
     app's log must say SetForegroundWindow was refused, and the Asset browser must still read (Harbor
     listed). The app is then brought to the front and driven through UI Automation and real
     keys and clicks, which go only to the app while it is in front, and a click only when the window
     under the point is the one meant (Win32's top-level window there, so a floating window of the
     app's own is told from the main window).
     The steps, each a line of the plan this script prints first:
       grabs of the Asset browser, the Inspector, Review and Libraries (each a PNG of the window that
       holds the panel, which must not be one flat colour; Libraries opens as a floating window of its
       own, so that window is grabbed, then closed before the browser steps);
       the Asset browser's context menu opened once with the Menu key and once with Shift+F10, counting
       the menus open in UI Automation's tree after each (exactly one; a Qt Quick menu raises no
       MenuOpened event);
       a press on another control while that menu is open: the menu closes and the keyboard is on the
       control pressed;
       Space held for quick look, then another window in front: the quick look ends with the hold;
       Libraries' delete question opened from the keyboard: Cancel has the keyboard (a grab shows its
       focus ring), and Escape gives the keyboard back to Delete;
       another window in front and the app back: the keyboard is on the control it was on;
       the core stopped with thumbnails in view: the tiles stay, the top bar says so (a grab), and the
       app gets a core back.
     Each Ctrl+7 is checked: the Asset browser must be in front within 5 s (its pane in UI Automation's
     tree, which leaves out a tab behind another), or its tab is clicked, and a line says which. On a
     timeout for Harbor, the main window is grabbed, Windows' state of it printed, and it is minimised,
     restored and brought to the front; a line says whether Harbor came in 10 s more (if it did, the
     step still fails, and the steps after it run). The steps that need the lantern tile are skipped,
     one line each and no input, when the Asset browser never listed it.
  3. lil-image is closed; the app's and the core's logs are then copied, masked, to
     -DiagDir\run-<stamp>-logs, on every run, and at the end, passed or failed, their qml_timer_stall
     and panel_not_shown lines are printed (Task 38, part 5). Then the test cores are stopped (only PIDs recorded here), the test
     channel's registry keys, temporary root and Qt cache folder removed, and the pop-up told it is
     done. The grabs stay in -GrabDir. Exit 0 only when every check passed and the cleanup was complete.
  Every `lil` call is limited to 30 s (sandbox-common.ps1's Invoke-LilTimed), and no input or wait goes
  on past the pop-up's cap less 30 s.
  An absence (a menu, the delete question or quick look gone) is proved by sandbox-common.ps1's
  Assert-Gone: three whole walks, each of which must see the top bar.
  -DryRun prints the plan and runs the self-tests (the input guards, the Win32 window helpers on
  windows already there, the flat-colour check, the fixture pictures, the lantern tile's gate, the
  log copy and the lines picked from it, Ctrl+7's fallback decision, the Harbor timeout's, the front-held start's order and
  its reading of the refusal line, and the open-menu count's)
  with no pop-up, no core, no window and no input: it starts nothing.
#>
param(
    # The repository whose build/dev/deploy is checked: by default this script's own.
    [string]$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path,
    [string]$Deploy = '',
    # Where the grabs go: by default build\dev\browser-check.
    [string]$GrabDir = '',
    # Where a run leaves the app's logs: by default build\dev\browser-check\diag.
    [string]$DiagDir = '',
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
if (-not $Deploy) { $Deploy = Join-Path $Repo 'build\dev\deploy' }
if (-not $GrabDir) { $GrabDir = Join-Path $Repo 'build\dev\browser-check' }
if (-not $DiagDir) { $DiagDir = Join-Path $GrabDir 'diag' }
$lil = Join-Path $Deploy 'lil.exe'
$image = Join-Path $Deploy 'lil-image.exe'
$results = [System.Collections.Generic.List[string]]::new()
$failures = [System.Collections.Generic.List[string]]::new()
function Pass([string]$what) { $what = Hide-Paths $what; $results.Add("PASS $what"); Write-Host "PASS $what" }
function Fail([string]$what) { $what = Hide-Paths $what; $failures.Add($what); $results.Add("FAIL $what"); Write-Host "FAIL $what" }
function Check([bool]$ok, [string]$what) { if ($ok) { Pass $what } else { Fail $what } }
# Invoke-LilTimed, the stretch's deadline, Retry-Walk, Hide-Paths and the masked log copy.
. (Join-Path $PSScriptRoot 'sandbox-common.ps1')
Add-Type -AssemblyName System.Drawing

# --- The plan ------------------------------------------------------------------------------------
$plan = @(
    'the hands-off pop-up: 10 s of warning, then about 4 minutes',
    'a test channel under a new temporary root; the fixture workspace through lil: project Harbor, asset lantern (one round of three takes), asset buoy (version 1), swatch Tidepool',
    'lil-image starts on the test channel while a window of the check''s own holds the front and keeps it (the foreground locked, as another program would hold it): the app''s log says SetForegroundWindow was refused; the lock goes, the window closes, the app is brought to the front, and the top bar says the core is connected',
    'Asset browser (Ctrl+7, or a click on its tab when Ctrl+7 does not bring it to the front, read from its pane in UI Automation''s tree: printed): after that start it still reads, Harbor is listed; on Harbor: grab 1-browser.png, not one flat colour',
    'on a timeout for Harbor: whether the Asset browser is in front and the source rows UI Automation sees are printed; grab 1-browser-timeout.png; whether Windows sees the main window as minimised and in front, printed; the window minimised, restored and brought to the front, then 10 s more for Harbor, and a line says whether it came (if it did, the step still fails and the steps after it run)',
    'the steps that need the lantern tile (Inspector, the context menu, the press on another control, Space held, the keyboard after another window) are skipped, one line each and no input, when the Asset browser never listed it',
    'Inspector (Ctrl+8) with lantern selected: grab 2-inspector.png, not one flat colour',
    'Review (Ctrl+9) of lantern: grab 3-review.png, not one flat colour',
    'Libraries (Ctrl+0) with Tidepool chosen: grab 4-libraries.png of the window Libraries is in (floating or docked: printed), not one flat colour',
    'Libraries: Delete pressed from the keyboard; the delete question has Cancel on the keyboard; grab 5-libraries-delete.png of the window the question is in (its focus ring); Escape closes it and gives the keyboard back to Delete',
    'Libraries'' floating window closed (when it floats), so it covers nothing in the browser steps',
    'Asset browser: the Menu key on the current tile opens one context menu (the menus open in UI Automation''s tree counted and printed: exactly one); Escape closes it',
    'Asset browser: Shift+F10 on the current tile opens one context menu (the menus open in UI Automation''s tree counted and printed: exactly one); Escape closes it',
    'Asset browser: with the context menu open, a click on the search field closes the menu and leaves the keyboard on the search field',
    'Asset browser: Space held on lantern opens quick look; another window in front ends the hold, so quick look is gone',
    'another window in front, then the app back: the keyboard is on the tile it was on',
    'the core stopped with the thumbnails in view: the tiles stay, the top bar says the core is gone; grab 6-browser-core-stopped.png; the app gets a core back within 60 s',
    'every run: the app''s and the core''s logs copied, masked, to build\dev\browser-check\diag\run-<stamp>-logs (its path printed); at the end, passed or failed, their qml_timer_stall and panel_not_shown lines printed',
    'cleanup: lil-image closed, the test cores stopped, the channel''s keys, root and Qt cache removed; the pop-up told it is done'
)
$left = @(
    'whether a floating panel latches "shown" while the app starts minimised (nothing outside the app can read it)',
    'whether one frame at the top is painted between a grid reset and the queued restore (one frame: no grab can be timed to it)',
    'the Jobs panel''s batch rule while scrolling a real long queue (the fixture has no batch of real jobs)',
    'Escape or Cancel after a cancelled "Loose file..." (a system file dialog: this script sends it no input)',
    'Tab with nothing shown in the Inspector (no key clears the selection without other effects)',
    'a screen reader on Compare''s active side and Survey''s cells (Narrator, by ear)',
    'the focus ring of a popup opened from the keyboard, beyond the delete question''s grab (by eye)',
    'home-check.ps1''s step (e), desktop_open_routes_to_inspector, desktop_copy_pastes_png and desktop_clipboard: their own scripts and the Sandbox runner',
    'spike 13 section 8''s drag measurements and the copy-never-move check: the spike''s own script',
    'T26 R2: Libraries'' keyboard after a switch or a deletion while the window is inactive (no step here changes Libraries while another window is in front)'
)
function Write-Plan {
    $i = 0
    foreach ($p in $plan) { ++$i; Write-Host ("PLAN {0,2}. {1}" -f $i, $p) }
    foreach ($l in $left) { Write-Host "LEFT for the owner's look: $l" }
}

# --- The test channel ------------------------------------------------------------------------
$channel = 'test-browsercheck'
$root = Join-Path ([IO.Path]::GetTempPath()) ("lil-browsercheck-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
$corePids = [System.Collections.Generic.HashSet[int]]::new()
function Enter-TestChannel {
    # First, before anything that can throw: every `lil` from here on is on the test channel.
    $env:LIL_CHANNEL = $channel
    $env:LIL_TEST_ROOT = $root
    New-Item -ItemType Directory $root | Out-Null
    foreach ($s in 'roaming', 'local', 'profile', 'places', 'pictures') { New-Item -ItemType Directory (Join-Path $root $s) | Out-Null }
    Set-Location -LiteralPath $root
}
function Invoke-Lil([string[]]$a) {
    $r = Invoke-LilTimed $a
    if ($r.ExitCode -ne 0) { throw "lil $(($a | Select-Object -First 2) -join ' ') exited $($r.ExitCode): $($r.Output -join ' ')" }
    return ($r.Output -join "`n")
}
function Invoke-Tool([string]$tool, [hashtable]$arguments) {
    return (Invoke-Lil @('call', $tool, ($arguments | ConvertTo-Json -Compress -Depth 8)) | ConvertFrom-Json -DateKind String)
}
# The running test core's PID, from its own hello (recorded), or 0 with none.
function Get-CorePid {
    $r = Invoke-LilTimed @('--no-start', 'status')
    if ($r.ExitCode -ne 0) { return 0 }
    $m = [regex]::Match(($r.Output -join "`n"), 'pid (\d+), channel (\S+?)\)')
    if (-not $m.Success -or $m.Groups[2].Value -notlike '*browsercheck*') { return 0 }
    $id = [int]$m.Groups[1].Value
    [void]$corePids.Add($id)
    return $id
}
function Test-OurCore([int]$id) {
    $p = Get-Process -Id $id -ErrorAction SilentlyContinue
    return ($p -and $p.ProcessName -eq 'lil-core' -and $p.Path -and $p.Path.StartsWith($Deploy, [StringComparison]::OrdinalIgnoreCase))
}
function Exit-TestChannel {
    if ($env:LIL_CHANNEL -ne $channel) { Write-Host 'the test channel was never entered: nothing to clean up'; return }
    if (-not $DryRun) {
        try { [void](Get-CorePid) } catch { }
        try { [void](Invoke-LilTimed @('core', 'stop', '--timeout-secs', '20')) } catch { }
        Start-Sleep -Milliseconds 500
        foreach ($id in $corePids) {
            if (Test-OurCore $id) { Write-Host "stopping the test core, pid $id"; Stop-Process -Id $id -Force }
        }
    }
    try { Set-Location -LiteralPath $Repo } catch { }
    Remove-Item Env:LIL_CHANNEL, Env:LIL_TEST_ROOT -ErrorAction SilentlyContinue
    if (-not $DryRun) {
        $capitalised = $channel.Substring(0, 1).ToUpperInvariant() + $channel.Substring(1)
        $keys = "HKCU:\Software\LILITH-$channel", "HKCU:\Software\Classes\lil-$channel",
                "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\LILITH.Suite.$capitalised"
        foreach ($k in $keys) {
            if (Test-Path $k) { try { Remove-Item -Recurse -Force $k } catch { Write-Host "note: $_" } }
            if (Test-Path $k) { Fail "cleanup: $k is still there" }
        }
    }
    for ($i = 0; $i -lt 20 -and (Test-Path -LiteralPath $root); ++$i) {
        try { Remove-Item -Recurse -Force -LiteralPath $root } catch { Start-Sleep -Milliseconds 500 }
    }
    if (Test-Path -LiteralPath $root) { Fail "cleanup: $root is still there" }
    if (-not $DryRun) {
        # Qt's qmlcache goes to the channel's own folder under the real local data folder.
        $cache = Join-Path $env:LOCALAPPDATA "LILITH-$channel"
        for ($i = 0; $i -lt 20 -and (Test-Path -LiteralPath $cache); ++$i) {
            try { Remove-Item -Recurse -Force -LiteralPath $cache } catch { Start-Sleep -Milliseconds 500 }
        }
        if (Test-Path -LiteralPath $cache) { Fail "cleanup: $cache is still there" }
        foreach ($id in $corePids) {
            $p = Get-Process -Id $id -ErrorAction SilentlyContinue
            if ((Test-OurCore $id) -and -not $p.WaitForExit(5000)) { Fail "cleanup: the test core, pid $id, is still running" }
        }
        Assert-PipeFree $channel
    }
}
# Refuses a channel already taken (a core or an app serves it, or a lil-image from this deploy runs),
# before anything can stop or change what runs on it.
function Assert-ChannelFree {
    $taken = ''
    if ((Get-ChannelPipes $channel).Count -gt 0) { $taken = 'a core or an app already serves it' }
    $apps = @(Get-Process -Name 'lil-image' -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($Deploy, [StringComparison]::OrdinalIgnoreCase) })
    if ($apps.Count -gt 0) { $taken = "a lil-image from this deploy runs (pid $($apps[0].Id))" }
    if ($taken) {
        Set-Location -LiteralPath $Repo
        Remove-Item Env:LIL_CHANNEL, Env:LIL_TEST_ROOT -ErrorAction SilentlyContinue
        Remove-Item -Recurse -Force -LiteralPath $root -ErrorAction SilentlyContinue
        throw "refused: the test channel is taken: $taken"
    }
}

# --- Pictures: the fixture's, and the flat-colour check ------------------------------------------
# A picture of the fixture: a diagonal gradient with a few discs, different for each `seed`.
function New-FixturePng([string]$path, [int]$seed) {
    $bmp = [System.Drawing.Bitmap]::new(640, 480)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $hue = ($seed * 67) % 360
        $a = [System.Drawing.Color]::FromArgb(255, (40 + $hue / 2) % 256, 60, 140)
        $b = [System.Drawing.Color]::FromArgb(255, 230, (90 + $hue) % 256, 70)
        $brush = [System.Drawing.Drawing2D.LinearGradientBrush]::new([System.Drawing.Point]::new(0, 0), [System.Drawing.Point]::new(640, 480), $a, $b)
        $g.FillRectangle($brush, 0, 0, 640, 480)
        $brush.Dispose()
        for ($i = 0; $i -lt 3 + $seed; ++$i) {
            $disc = [System.Drawing.SolidBrush]::new([System.Drawing.Color]::FromArgb(200, 250, 250, 230 - 30 * $i))
            $g.FillEllipse($disc, 60 + 110 * $i, 120 + 40 * (($i + $seed) % 3), 90, 90)
            $disc.Dispose()
        }
    } finally { $g.Dispose() }
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}
# How many colours a grid of samples over the picture finds (every 8th pixel each way).
function Get-SampledColours([System.Drawing.Bitmap]$bmp) {
    $seen = [System.Collections.Generic.HashSet[int]]::new()
    for ($y = 0; $y -lt $bmp.Height; $y += 8) {
        for ($x = 0; $x -lt $bmp.Width; $x += 8) { [void]$seen.Add($bmp.GetPixel($x, $y).ToArgb()) }
    }
    return $seen.Count
}
# Not one flat colour: at least 8 colours among the samples (a blank window with a caret has fewer).
function Test-NotFlat([System.Drawing.Bitmap]$bmp) { return ((Get-SampledColours $bmp) -ge 8) }
function Test-FlatCheck {
    $flat = [System.Drawing.Bitmap]::new(320, 200)
    $g = [System.Drawing.Graphics]::FromImage($flat)
    $g.Clear([System.Drawing.Color]::FromArgb(255, 30, 30, 34))
    $g.Dispose()
    Check (-not (Test-NotFlat $flat)) 'self-test: one flat colour reads as flat'
    $flat.SetPixel(8, 8, [System.Drawing.Color]::White)
    Check (-not (Test-NotFlat $flat)) 'self-test: a flat picture with one odd pixel still reads as flat'
    $flat.Dispose()
    $png = Join-Path $root 'pictures\self-test.png'
    New-FixturePng $png 1
    $pic = [System.Drawing.Bitmap]::new($png)
    $n = Get-SampledColours $pic
    $pic.Dispose()
    Check ($n -ge 8) "self-test: a fixture picture is not flat ($n colours sampled)"
}

# --- Windows and input ---------------------------------------------------------------------------
if (-not ('LilBrowserCheck.Win' -as [type])) {
    Add-Type -Namespace LilBrowserCheck -Name Win -MemberDefinition @'
public struct POINT { public int X; public int Y; }
public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
[DllImport("user32.dll")] public static extern System.IntPtr WindowFromPoint(POINT point);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr hwnd);
[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr hwnd, out uint processId);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, System.UIntPtr extra);
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, System.UIntPtr extra);
[DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr hwnd, out RECT rect);
[DllImport("user32.dll")] public static extern bool PrintWindow(System.IntPtr hwnd, System.IntPtr hdc, uint flags);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern System.IntPtr GetAncestor(System.IntPtr hwnd, uint flags);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr hwnd);
[DllImport("user32.dll")] public static extern System.IntPtr GetWindow(System.IntPtr hwnd, uint cmd);
[DllImport("user32.dll")] public static extern System.IntPtr GetDesktopWindow();
[DllImport("user32.dll")] public static extern bool IsIconic(System.IntPtr hwnd);
[DllImport("user32.dll")] public static extern bool ShowWindowAsync(System.IntPtr hwnd, int cmd);
[DllImport("user32.dll")] public static extern bool LockSetForegroundWindow(uint code);
'@
}
function Get-WindowProcessId([System.IntPtr]$hwnd) {
    [uint32]$owner = 0
    [void][LilBrowserCheck.Win]::GetWindowThreadProcessId($hwnd, [ref]$owner)
    return [int]$owner
}
# The top-level window that holds `hwnd` (GetAncestor's GA_ROOT): a window of its own, owned or not.
function Get-RootWindow([System.IntPtr]$hwnd) {
    if ($hwnd -eq [System.IntPtr]::Zero) { return [System.IntPtr]::Zero }
    return [LilBrowserCheck.Win]::GetAncestor($hwnd, 2)
}
# The top-level window under the point, as Win32 sees it (z-order, owned windows over their owner).
function Get-RootWindowAt([int]$x, [int]$y) {
    $point = [LilBrowserCheck.Win+POINT]::new()
    $point.X = $x
    $point.Y = $y
    return (Get-RootWindow ([LilBrowserCheck.Win]::WindowFromPoint($point)))
}
function Assert-AppInFront {
    Assert-InStretch
    for ($i = 0; $i -lt 5; ++$i) {
        if ((Get-WindowProcessId ([LilBrowserCheck.Win]::GetForegroundWindow())) -eq $script:app.Id) { return }
        Start-Sleep -Milliseconds 200
    }
    throw 'no input sent: another program''s window is in front'
}
# The point is the app's, and its top-level window is the one meant: `hwnd`, by default the main
# window. Another window of the app's own (the floating Libraries window over the grid) is refused too.
function Assert-AppAt([int]$x, [int]$y, [System.IntPtr]$hwnd = [System.IntPtr]::Zero) {
    Assert-InStretch
    $point = [LilBrowserCheck.Win+POINT]::new()
    $point.X = $x
    $point.Y = $y
    # The process of the window that is hit, which gets the click; then that window's top-level window.
    $hit = [LilBrowserCheck.Win]::WindowFromPoint($point)
    if ((Get-WindowProcessId $hit) -ne $script:app.Id) {
        throw "no input sent: another program's window is at $x,$y"
    }
    $under = Get-RootWindow $hit
    if ($hwnd -eq [System.IntPtr]::Zero -and $script:main) { $hwnd = [System.IntPtr]$script:main.Current.NativeWindowHandle }
    if ($hwnd -eq [System.IntPtr]::Zero -or $under -ne (Get-RootWindow $hwnd)) {
        throw "no input sent: another window of the app's is at $x,$y, not the one meant"
    }
}
# The guards, with no input: a process that owns no window is never in front or under a point, and
# past the stretch's deadline they stop before looking.
function Self-Test {
    $script:app = [pscustomobject]@{ Id = -1 }
    $refused = 0
    try { Assert-AppInFront } catch { if ("$_" -like 'no input sent*') { ++$refused } }
    try { Assert-AppAt 0 0 } catch { if ("$_" -like 'no input sent*') { ++$refused } }
    $script:stopAt = [DateTime]::UtcNow.AddSeconds(-1)
    $late = 0
    foreach ($guard in { Assert-AppInFront }, { Assert-AppAt 0 0 }, { Send-Keys '{ESC}' }, { Press-Key 0x5D }) {
        try { & $guard } catch { if ("$_" -like "out of the stretch's time*") { ++$late } }
    }
    $script:stopAt = $null
    $script:app = $null
    Check ($refused -eq 2) "self-test: the guards refuse a window that isn't the app's ($refused of 2)"
    Check ($late -eq 4) "self-test: past the stretch's deadline no input goes ($late of 4)"
    Test-WindowHelpers
}
# The Win32 helpers on windows that are already there (this script has none of its own, and a dry run
# opens none): a top-level window with a child window, and the window at 0,0 standing in for the app's.
function Test-WindowHelpers {
    $W = [LilBrowserCheck.Win]
    $top = $W::GetWindow($W::GetDesktopWindow(), 5)
    $child = [System.IntPtr]::Zero
    for ($i = 0; $i -lt 1000 -and $top -ne [System.IntPtr]::Zero; ++$i) {
        $child = $W::GetWindow($top, 5)
        if ($child -ne [System.IntPtr]::Zero) { break }
        $top = $W::GetWindow($top, 2)
    }
    if ($child -eq [System.IntPtr]::Zero) { Fail 'self-test: no top-level window with a child window to try GetAncestor on'; return }
    Check ((Get-RootWindow $child) -eq $top) 'self-test: GetAncestor(GA_ROOT) climbs from a child window to its top-level window'
    Check ((Get-RootWindow $top) -eq $top) 'self-test: a top-level window is its own root'
    Check (-not $W::IsWindowVisible([System.IntPtr]::Zero)) 'self-test: IsWindowVisible reads no window as not visible'
    # The click guard: the process at the point is "the app's", but the window meant is another one.
    $origin = [LilBrowserCheck.Win+POINT]::new()
    $hit = $W::WindowFromPoint($origin)
    $under = Get-RootWindow $hit
    if ($under -eq [System.IntPtr]::Zero) { Fail 'self-test: no window at 0,0 to try the click guard on'; return }
    $other = if ($top -ne $under) { $top } else { $W::GetWindow($top, 2) }
    if ($other -eq [System.IntPtr]::Zero) { Fail 'self-test: no other top-level window to try the click guard on'; return }
    $script:app = [pscustomobject]@{ Id = (Get-WindowProcessId $hit) }
    $verdicts = @()
    foreach ($meant in $under, $other) {
        try { Assert-AppAt 0 0 $meant; $verdicts += 'sent' } catch { $verdicts += if ("$_" -like 'no input sent: another window of the app*') { 'refused' } else { "$_" } }
    }
    $script:app = $null
    Check ($verdicts[0] -eq 'sent' -and $verdicts[1] -eq 'refused') "self-test: the click guard takes only the window meant, not another of the same process ($($verdicts -join ', '))"
    Test-WindowLookups
}
# Top-Window and Assert-FocusOnTile, with no input and no window of this script's: Top-Window on a
# child window that shows at its centre gives its top-level window (as the floating Libraries window
# is found from Tidepool), and the focus check takes the tile and the grid and nothing else.
function Test-WindowLookups {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $W = [LilBrowserCheck.Win]
    $top = $W::GetWindow($W::GetDesktopWindow(), 5)
    $child = [System.IntPtr]::Zero
    for ($i = 0; $i -lt 1000 -and $top -ne [System.IntPtr]::Zero -and $child -eq [System.IntPtr]::Zero; ++$i) {
        if ($W::IsWindowVisible($top)) {
            for ($c = $W::GetWindow($top, 5); $c -ne [System.IntPtr]::Zero; $c = $W::GetWindow($c, 2)) {
                $r = [LilBrowserCheck.Win+RECT]::new()
                if (-not $W::IsWindowVisible($c) -or -not $W::GetWindowRect($c, [ref]$r) -or $r.Right - $r.Left -lt 4 -or $r.Bottom - $r.Top -lt 4) { continue }
                $hit = Get-RootWindowAt ([int](($r.Left + $r.Right) / 2)) ([int](($r.Top + $r.Bottom) / 2))
                if ($hit -eq $top) { $child = $c; break }
            }
        }
        if ($child -eq [System.IntPtr]::Zero) { $top = $W::GetWindow($top, 2) }
    }
    if ($child -eq [System.IntPtr]::Zero) {
        Fail 'self-test: no child window shows at its centre to try Top-Window on'
    } else {
        $script:app = [pscustomobject]@{ Id = (Get-WindowProcessId $top) }
        $found = [System.IntPtr]::Zero
        try { $found = [System.IntPtr](Top-Window ([System.Windows.Automation.AutomationElement]::FromHandle($child))).Current.NativeWindowHandle } catch { Write-Host "Top-Window: $_" }
        $script:app = $null
        Check ($found -eq $top) "self-test: Top-Window gives a child window's top-level window, from Win32 ($found, the top-level window $top)"
    }
    # Get-FocusName, stood in for here: Assert-FocusOnTile calls this scope's.
    $verdicts = foreach ($stubbed in 'lantern, current', 'Assets', 'Cancel') {
        function Get-FocusName { $stubbed }
        try { Assert-FocusOnTile; 'goes on' } catch { if ("$_" -like "the keyboard isn't on the lantern tile*") { 'stops' } else { "$_" } }
    }
    Check (($verdicts -join ', ') -eq 'goes on, goes on, stops') "self-test: a step needing the tile goes on with the tile or the grid, and stops on another control ($($verdicts -join ', '))"
}
# The top-level window that shows `e`, from Win32: the window at the element's centre, then its root.
# Not UI Automation's tree, where an owned window (a floating dock) sits under its owner.
function Top-Window($e) {
    $r = $e.Current.BoundingRectangle
    $x = [int]($r.X + $r.Width / 2)
    $y = [int]($r.Y + $r.Height / 2)
    $root = Get-RootWindowAt $x $y
    if ($root -eq [System.IntPtr]::Zero -or (Get-WindowProcessId $root) -ne $script:app.Id) {
        throw "the window at $x,$y (the centre of '$($e.Current.Name)') isn't the app's"
    }
    return [System.Windows.Automation.AutomationElement]::FromHandle($root)
}
# A step whose reading needs the keyboard on the lantern tile (or on the grid that holds it) fails here,
# before its cover window, when it isn't: a stray window then shows as what it is.
function Assert-FocusOnTile {
    $focus = Get-FocusName
    if ($focus -notlike 'lantern*' -and $focus -ne 'Assets') {
        throw "the keyboard isn't on the lantern tile (on '$focus'), so the step stopped before its cover window"
    }
}
# Keys through SendKeys, to the app only, while it is in front.
function Send-Keys([string]$keys) {
    Assert-AppInFront
    [System.Windows.Forms.SendKeys]::SendWait($keys)
    Start-Sleep -Milliseconds 300
}
# One key's press and release (a virtual-key code SendKeys has no name for, such as the Menu key).
function Press-Key([byte]$vk) {
    Assert-AppInFront
    [LilBrowserCheck.Win]::keybd_event($vk, 0, 0, [System.UIntPtr]::Zero)
    [LilBrowserCheck.Win]::keybd_event($vk, 0, 2, [System.UIntPtr]::Zero)
    Start-Sleep -Milliseconds 300
}
# A real click at an element's centre, with the app in front and the window meant under the point:
# `window`, a top-level window of the app's, by default the main window.
function Click-Element($e, $window = $null) {
    $r = $e.Current.BoundingRectangle
    $x = [int]($r.X + $r.Width / 2)
    $y = [int]($r.Y + $r.Height / 2)
    if (-not $window) { $window = $script:main }
    $hwnd = [System.IntPtr]$window.Current.NativeWindowHandle
    Assert-AppInFront
    Assert-AppAt $x $y $hwnd
    [void][LilBrowserCheck.Win]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 100
    Assert-AppAt $x $y $hwnd
    [LilBrowserCheck.Win]::mouse_event(2, 0, 0, 0, [System.UIntPtr]::Zero)
    [LilBrowserCheck.Win]::mouse_event(4, 0, 0, 0, [System.UIntPtr]::Zero)
    Start-Sleep -Milliseconds 400
}
# --- The lantern tile's gate, the failure logs and Ctrl+7's fallback ---------------------------
# Whether the Asset browser has listed the lantern tile: the steps that need it are skipped without it.
$script:tileSeen = $false
# A step that needs the lantern tile: when the tile was never seen, one line and no input.
function Step-NeedsTile([string]$what, [scriptblock]$body) {
    if (-not $script:tileSeen) { Fail "$what skipped: the lantern tile was never seen"; return }
    Step $what $body
}
# Where a run's logs go: a folder of this run's under `diag`.
function Get-RunLogsDir([string]$diag) { Join-Path $diag "run-$script:runStamp-logs" }
# A path under the repository as a path from it; any other path masked.
function Get-RepoRelative([string]$path) {
    $full = [IO.Path]::GetFullPath($path)
    $base = $Repo.TrimEnd('\') + '\'
    if ($full.StartsWith($base, [StringComparison]::OrdinalIgnoreCase)) { return $full.Substring($base.Length) }
    return (Hide-Paths $full)
}
# Every run, passed or failed: the logs in `logs` (the app's and the core's: one folder) copied, masked,
# into a folder of this run's under `diag`, whose path is printed; the folder, or $null with no copy.
function Save-RunLogs([string]$logs, [string]$diag) {
    if (-not (Test-Path -LiteralPath $logs)) { Write-Host "no logs to keep: $(Hide-Paths $logs) isn't there"; return $null }
    $to = Get-RunLogsDir $diag
    Copy-MaskedLogs $logs $to
    Write-Host "the app's and the core's logs, masked, in $(Get-RepoRelative $to)"
    return $to
}
# The lines of the kept logs in `dir` (masked already) that say qml_timer_stall or panel_not_shown
# (Task 38, part 5), in file order; none when `dir` is $null or isn't there.
function Get-LogMarks([string]$dir) {
    if (-not $dir -or -not (Test-Path -LiteralPath $dir)) { return @() }
    return @(Get-ChildItem -LiteralPath $dir -Recurse -File | Sort-Object FullName | ForEach-Object {
        [IO.File]::ReadAllLines($_.FullName) | Where-Object { $_.Contains('qml_timer_stall') -or $_.Contains('panel_not_shown') }
    })
}
# Show-Browser's decision once Ctrl+7's wait is over: whether the Asset browser's tab must be clicked,
# from the names of the panes UI Automation sees. Qt leaves an item that isn't visible out of the tree,
# and a dock behind another tab isn't, so the Asset browser is in front exactly when its pane (BrowserPanel:
# Accessible.Pane named "Asset browser") is there. (Its tab has the same name, but is a TabItem. A tab's
# UIA "selected" is Qt's `focused`, not DockTabBar's `selected`, so it can't say which tab is in front.)
function Test-NeedsTabClick([string[]]$panes) {
    return (-not (@($panes) | Where-Object { $_ -eq 'Asset browser' }))
}
# On the Harbor timeout (`timeout`, the error): what UI Automation sees, a grab, and Windows' state of the
# main window; then the window minimised, restored and brought to the front, and 10 s more for Harbor.
# A line says whether Harbor came. If it did, the step fails here but Harbor is handed back, so the
# steps after it can run; if it didn't, the first timeout is thrown again.
function Resolve-HarborTimeout($timeout) {
    Write-SourcesSeen
    try { Save-Grab '1-browser-timeout.png' } catch { Rethrow-Stretch $_; Write-Host "on the Harbor timeout, the grab wasn't saved: $_" }
    $harbor = $null
    try {
        Write-MainWindowState
        Restore-MainWindow
        $harbor = Wait-For { Find-NameStarting 'Harbor' $CT::ListItem } 10 'the Harbor source after the restore'
    } catch { Rethrow-Stretch $_; if ("$_" -notlike 'timed out after*') { Write-Host "the minimise and restore stopped: $_" } }
    if (-not $harbor) {
        Write-Host "after the minimise and restore, the Harbor source still didn't come in 10 s"
        throw $timeout
    }
    Write-Host "after the minimise and restore, the Harbor source came: Qt's state of the main window was out of step with Windows'"
    Fail 'the Harbor source came only after the main window was minimised and restored'
    return $harbor
}
# Whether the app's log lines have the line Activation.cpp writes when Windows refuses the app the front.
function Test-RefusalLogged([string[]]$lines) {
    return [bool](@($lines) | Where-Object { $_ -like '*SetForegroundWindow was refused*' })
}
# Whether exactly one menu is open, from the names of the menus UI Automation's tree has.
function Test-OneMenuOpen([string[]]$menus) { return (@($menus).Count -eq 1) }
# lil-image started while a window of this script's holds the front: that window is brought to the
# front, and the foreground is locked (LockSetForegroundWindow, which only the foreground process may
# call), so the start can't take it, as when another program is in front; without the lock, a
# process this script starts while it is in front may take the front. Then the app's log must say the
# front was refused, within 15 s. The waits pump the window's messages, so Windows never takes it for a
# hung one. The lock goes and the window closes whatever happens.
function Start-AppFrontHeld {
    $cover = Show-Cover
    $refused = $false
    try {
        Lock-Foreground $true
        try {
            Start-App
            try {
                [void](Wait-For { [System.Windows.Forms.Application]::DoEvents(); if (Test-RefusalLogged (Get-AppLogLines)) { $true } } 15 'the refusal line in the app''s log')
                $refused = $true
            } catch { Rethrow-Stretch $_; if ("$_" -notlike 'timed out after*') { throw } }
        } finally { Lock-Foreground $false }
    } finally { $cover.Close(); $cover.Dispose() }
    Check $refused 'lil-image started while a window of the check''s own held the front: the app''s log says SetForegroundWindow was refused'
}
# The gate, with Fail and Step stood in for in a scope of its own (not this one, whose Check needs the
# real Fail): a step needing the tile is one "skipped" line and runs nothing when the tile was never
# seen, and runs as a step when it was.
function Test-TileGate {
    $lines = [System.Collections.Generic.List[string]]::new()
    $verdicts = foreach ($seen in $false, $true) {
        $lines.Clear()
        $script:tileSeen = $seen
        & {
            function Fail([string]$what) { $lines.Add("FAIL $what") }
            function Step([string]$what, [scriptblock]$body) { $lines.Add("step $what"); & $body }
            Step-NeedsTile 'Inspector' { $lines.Add('input sent') }
        }
        $lines -join ' / '
    }
    $script:tileSeen = $false
    Check ($verdicts[0] -eq 'FAIL Inspector skipped: the lantern tile was never seen' -and $verdicts[1] -eq 'step Inspector / input sent') "self-test: a step needing the lantern tile is one skipped line and sends nothing when the tile was never seen, and runs when it was ($($verdicts -join '; '))"
}
# Ctrl+7's fallback decision on stubbed pane names: no click with the Asset browser's pane in the tree,
# a click with another pane, a name that only starts the same, or none.
function Test-BrowserFallback {
    $verdicts = foreach ($stubbed in @('Asset browser'), @('Inspector', 'Asset browser'), @('Review'), @('Asset browser filters'), @()) {
        if (Test-NeedsTabClick $stubbed) { 'click' } else { 'none' }
    }
    Check (($verdicts -join ', ') -eq 'none, none, click, click, click') "self-test: Ctrl+7's fallback clicks the Asset browser's tab only when its pane isn't in UI Automation's tree ($($verdicts -join ', '))"
}
# On the Harbor timeout, with UI Automation, the grab, the window state, the restore and the wait stood
# in for in a scope of their own: the order of what is done; Harbor after the restore is a failed step
# that hands Harbor on; no Harbor after it throws the first timeout again.
function Test-HarborTimeout {
    $lines = [System.Collections.Generic.List[string]]::new()
    $verdicts = foreach ($came in $true, $false) {
        $lines.Clear()
        $got = & {
            function Write-SourcesSeen { $lines.Add('sources') }
            function Save-Grab([string]$name) { $lines.Add("grab $name") }
            function Write-MainWindowState { $lines.Add('state') }
            function Restore-MainWindow { $lines.Add('restore') }
            function Wait-For([scriptblock]$find, [int]$sec, [string]$what) {
                $lines.Add("wait $sec")
                if ($came) { return 'Harbor' }
                throw "timed out after $sec s waiting for $what"
            }
            function Fail([string]$what) { $lines.Add("FAIL $what") }
            function Write-Host([string]$line) { $lines.Add($line) }
            try { Resolve-HarborTimeout 'timed out after 15 s waiting for the Harbor source' } catch { "thrown: $_" }
        }
        "$got / $($lines -join ' / ')"
    }
    $want = @(
        "Harbor / sources / grab 1-browser-timeout.png / state / restore / wait 10 / after the minimise and restore, the Harbor source came: Qt's state of the main window was out of step with Windows' / FAIL the Harbor source came only after the main window was minimised and restored",
        "thrown: timed out after 15 s waiting for the Harbor source / sources / grab 1-browser-timeout.png / state / restore / wait 10 / after the minimise and restore, the Harbor source still didn't come in 10 s"
    )
    Check ($verdicts[0] -eq $want[0] -and $verdicts[1] -eq $want[1]) "self-test: on the Harbor timeout the window is grabbed, read, minimised and restored; Harbor after that fails the step and goes on, no Harbor throws the timeout ($($verdicts -join '; '))"
}
# The refusal line read from stubbed log lines, and the open-menu count on stubbed menu names: none,
# one, and the same menu twice.
function Test-LogAndMenuDecisions {
    $refusal = '{"fields":{"message":"SetForegroundWindow was refused: the taskbar button flashes; the front is held by process 1"}}'
    $took = '{"fields":{"message":"the window took the front"}}'
    $logs = foreach ($lines in @($refusal), @($took), @()) { if (Test-RefusalLogged $lines) { 'refused' } else { 'not' } }
    Check (($logs -join ', ') -eq 'refused, not, not') "self-test: the refusal line is found in the app's log, and only it ($($logs -join ', '))"
    $menus = foreach ($names in @(), @('Asset'), @('Asset', 'Asset')) { if (Test-OneMenuOpen $names) { 'one' } else { 'not one' } }
    Check (($menus -join ', ') -eq 'not one, one, not one') "self-test: the open-menu count passes exactly one menu ($($menus -join ', '))"
}
# The front-held start with the window, the lock, the start, the log and the wait stood in for in a
# scope of their own: the order; a refusal line is a PASS and none a FAIL; a start that throws still
# unlocks and closes the window.
function Test-FrontHeldStart {
    $lines = [System.Collections.Generic.List[string]]::new()
    $verdicts = foreach ($case in 'refused', 'took', 'throws') {
        $lines.Clear()
        $got = & {
            function Show-Cover {
                $c = [pscustomobject]@{}
                $c | Add-Member ScriptMethod Close { $lines.Add('close') }
                $c | Add-Member ScriptMethod Dispose { }
                $lines.Add('cover')
                return $c
            }
            function Lock-Foreground([bool]$on) { $lines.Add($(if ($on) { 'lock' } else { 'unlock' })) }
            function Start-App { $lines.Add('start'); if ($case -eq 'throws') { throw 'no window' } }
            function Get-AppLogLines { if ($case -eq 'refused') { @('x SetForegroundWindow was refused: y') } else { @('the window took the front') } }
            function Wait-For([scriptblock]$find, [int]$sec, [string]$what) {
                $lines.Add("wait $sec")
                $e = & $find
                if ($e) { return $e }
                throw "timed out after $sec s waiting for $what"
            }
            function Check([bool]$ok, [string]$what) { $lines.Add($(if ($ok) { 'PASS' } else { 'FAIL' })) }
            try { Start-AppFrontHeld; 'done' } catch { "thrown: $_" }
        }
        "$got / $($lines -join ' / ')"
    }
    $want = @('done / cover / lock / start / wait 15 / unlock / close / PASS',
              'done / cover / lock / start / wait 15 / unlock / close / FAIL',
              'thrown: no window / cover / lock / start / unlock / close')
    Check (($verdicts -join '; ') -eq ($want -join '; ')) "self-test: lil-image starts under the check's own window with the foreground locked, the refusal line passes and its absence fails, and the lock and the window go whatever happens ($($verdicts -join '; '))"
}
# The run's log copy, under the temporary root (Write-Host stood in for around it): every run's logs are
# copied into this run's folder under the diag folder given, masked; a missing log folder is one plain
# line; the qml_timer_stall and panel_not_shown lines are picked from the copy, and none from no copy.
# And -DiagDir's folder for it is build\dev\browser-check\diag.
function Test-RunLogs {
    $said = [System.Collections.Generic.List[string]]::new()
    $quiet = {
        param([string]$logs, [string]$diag)
        function Write-Host([string]$line) { $said.Add($line) }
        Save-RunLogs $logs $diag
    }
    $relative = Get-RepoRelative (Get-RunLogsDir $DiagDir)
    Check ($relative -match '^build\\dev\\browser-check\\diag\\run-\d{8}-\d{6}-logs$') "self-test: a run's logs go under build\dev\browser-check\diag\ ($relative)"
    $logs = Join-Path $root "local\LILITH-$channel\logs"
    New-Item -ItemType Directory -Force $logs | Out-Null
    $line = "{""msg"":""tool call ok"",""path"":""$($root.Replace('\', '\\'))\\places\\atelier"",""home"":""$($env:USERPROFILE.Replace('\', '\\'))""}"
    [IO.File]::WriteAllText((Join-Path $logs 'lil-core.log'), $line)
    $stall = '{"event":"qt_msg","type":"warning","msg":"qml_timer_stall: late_ms=4000 exposed=true active=false"}'
    $notShown = '{"event":"qt_msg","type":"warning","msg":"panel_not_shown: lil.panel.browser isn''t shown"}'
    [IO.File]::WriteAllLines((Join-Path $logs 'lil-image.2026-12-14.log'),
        [string[]]@('{"event":"first_frame"}', $stall, '{"event":"interactive"}', $notShown, '{"msg":"qml_timer_resumed: late_ms=6500"}'))
    $diag = Join-Path $root 'diag'
    $to = & $quiet $logs $diag
    $copied = if ($to) { Join-Path $to 'lil-core.log' } else { '' }
    $text = if ($copied -and (Test-Path -LiteralPath $copied)) { [IO.File]::ReadAllText($copied) } else { '' }
    $masked = $text -and $text.Contains('<root>') -and $text.Contains('%USERPROFILE%') -and
              $text.IndexOf($root.Replace('\', '\\'), [StringComparison]::OrdinalIgnoreCase) -lt 0 -and
              $text.IndexOf($env:USERPROFILE.Replace('\', '\\'), [StringComparison]::OrdinalIgnoreCase) -lt 0
    Check ($to -eq (Get-RunLogsDir $diag) -and $masked) "self-test: a run's logs are copied into this run's folder under the diag folder, masked, with no failure ($(if ($masked) { 'masked' } else { 'not masked' }))"
    $marks = Get-LogMarks $to
    Check ($marks.Count -eq 2 -and $marks[0] -eq $stall -and $marks[1] -eq $notShown) "self-test: the kept logs' qml_timer_stall and panel_not_shown lines are picked, and only those ($($marks.Count) line(s))"
    Check ((Get-LogMarks $null).Count -eq 0 -and (Get-LogMarks (Join-Path $root 'no-copy')).Count -eq 0) 'self-test: with no logs kept, no lines are picked'
    $missing = & $quiet (Join-Path $root 'no-logs') $diag
    Check ($null -eq $missing -and ($said | Where-Object { $_ -like 'no logs to keep: *' }).Count -eq 1) "self-test: with no logs to copy, one plain line says so ($($said.Count) line(s))"
}

if ($DryRun) {
    Write-Plan
    # This deploy's core and app processes: what a dry run must not add to. (Other checkouts' are theirs.)
    $ours = { @(Get-Process -Name 'lil-core', 'lil-image' -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($Deploy, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { $_.Id }) }
    $before = & $ours
    Add-Type -AssemblyName System.Windows.Forms
    # Physical pixels for UI Automation's rectangles and WindowFromPoint alike, as in the real run.
    [void][LilBrowserCheck.Win]::SetProcessDPIAware()
    Self-Test
    Test-TileGate
    Test-BrowserFallback
    Test-HarborTimeout
    Test-LogAndMenuDecisions
    Test-FrontHeldStart
    try {
        Enter-TestChannel
        Assert-ChannelFree
        Pass 'dry run: the test channel isn''t taken'
        Test-FlatCheck
        Test-RunLogs
        foreach ($i in 1..4) { New-FixturePng (Join-Path $root "pictures\take$i.png") $i }
        Check ((@(Get-ChildItem (Join-Path $root 'pictures') -Filter 'take*.png')).Count -eq 4) 'dry run: the four fixture pictures are written'
        Check (Test-Path -LiteralPath $lil) "dry run: $lil is deployed"
        Check (Test-Path -LiteralPath $image) "dry run: $image is deployed"
        Check (Test-Path -LiteralPath (Join-Path $Repo 'tools\sandbox\hands-off.ps1')) 'dry run: the hands-off pop-up is there'
    } catch { Fail "dry run: $_" } finally {
        try { Exit-TestChannel } catch { Fail "cleanup: $_" }
    }
    $after = @(& $ours | Where-Object { $before -notcontains $_ })
    Check ($after.Count -eq 0) "dry run: no core and no app was started ($($after.Count) new)"
    Write-Host ("{0} passed, {1} failed" -f ($results.Count - $failures.Count), $failures.Count)
    exit ([int]($failures.Count -gt 0))
}

# --- 1. The pop-up -------------------------------------------------------------------------------
Write-Plan
$state = Join-Path ([IO.Path]::GetTempPath()) ("lil-browsercheck-{0}.state" -f $PID)
$capSec = 600
$psi = [System.Diagnostics.ProcessStartInfo]::new((Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'))
foreach ($a in '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $Repo 'tools\sandbox\hands-off.ps1'),
               '-What', 'looks at the Asset browser, the Inspector, Review and Libraries', '-WarnSec', '10', '-RunSec', '240',
               '-CapSec', [string]$capSec, '-StateFile', $state, '-ParentPid', ([string]$PID)) { $psi.ArgumentList.Add($a) }
$psi.UseShellExecute = $false
$psi.CreateNoWindow = $true
[void][System.Diagnostics.Process]::Start($psi)
$deadline = (Get-Date).AddSeconds(30)
while (-not (Test-Path -LiteralPath "$state.shown")) {
    if (Test-Path -LiteralPath "$state.error") { throw "the hands-off pop-up failed: $(Get-Content -Raw "$state.error")" }
    if ((Get-Date) -gt $deadline) { throw 'the hands-off pop-up was not on screen within 30 s, so nothing ran' }
    Start-Sleep -Milliseconds 250
}
Start-Stretch $capSec
Start-Sleep -Seconds 10

# --- 2. The check --------------------------------------------------------------------------------
# Physical pixels for UI Automation's rectangles, the cursor and the grabs alike.
[void][LilBrowserCheck.Win]::SetProcessDPIAware()
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
$CT = [System.Windows.Automation.ControlType]
function Prop($p, $v) { [System.Windows.Automation.PropertyCondition]::new($p, $v) }
function And($a, $b) { [System.Windows.Automation.AndCondition]::new($a, $b) }
function Wait-For([scriptblock]$find, [int]$sec, [string]$what) {
    $end = (Get-Date).AddSeconds($sec)
    while ((Get-Date) -lt $end) {
        Assert-InStretch
        $e = & $find
        if ($e) { return $e }
        Start-Sleep -Milliseconds 200
    }
    throw "timed out after $sec s waiting for $what"
}
function App-Windows { @($AE::RootElement.FindAll($TS::Children, (Prop $AE::ProcessIdProperty $script:app.Id))) }
function Find-NameStarting([string]$prefix, $type = $null) {
    foreach ($w in App-Windows) {
        $cond = if ($type) { Prop $AE::ControlTypeProperty $type } else { [System.Windows.Automation.Condition]::TrueCondition }
        $all = Retry-Walk { $w.FindAll($TS::Descendants, $cond) }
        foreach ($e in $all) { try { if ($e.Current.Name.StartsWith($prefix)) { return $e } } catch { } }
    }
    return $null
}
# The names of the panes UI Automation sees in the app's windows: a panel behind another tab isn't
# among them (Test-NeedsTabClick).
function Get-PaneNames {
    $names = [System.Collections.Generic.List[string]]::new()
    foreach ($w in App-Windows) {
        $panes = Retry-Walk { $w.FindAll($TS::Descendants, (Prop $AE::ControlTypeProperty $CT::Pane)) }
        foreach ($p in $panes) { try { $names.Add($p.Current.Name) } catch { } }
    }
    return ,$names.ToArray()
}
function Get-InFront([string[]]$panes) { if (Test-NeedsTabClick $panes) { 'not in front' } else { 'in front' } }
# The pane names once the Asset browser's pane is among them, or as they are after `sec` seconds.
function Wait-BrowserTab([int]$sec) {
    $end = (Get-Date).AddSeconds($sec)
    while ($true) {
        Assert-InStretch
        $panes = Get-PaneNames
        if (-not (Test-NeedsTabClick $panes) -or (Get-Date) -gt $end) { return ,$panes }
        Start-Sleep -Milliseconds 200
    }
}
# Ctrl+7, then the Asset browser must be in front (its pane in the tree) within 5 s. If it isn't, that
# is said, and its tab is clicked (with Click-Element's guards), so the steps after it don't depend on
# the shortcut. A Check line says which brought it to the front.
function Show-Browser {
    $before = Get-InFront (Get-PaneNames)
    Send-Keys '^7'
    $panes = Wait-BrowserTab 5
    if (-not (Test-NeedsTabClick $panes)) {
        Pass "the Asset browser is in front by Ctrl+7 (before it: $before)"
        return
    }
    Write-Host "Ctrl+7 didn't bring the Asset browser to the front; clicking its tab"
    Click-Element (Wait-For { Find-NameStarting 'Asset browser' $CT::TabItem } 5 'the Asset browser tab')
    $panes = Wait-BrowserTab 5
    Check (-not (Test-NeedsTabClick $panes)) "the Asset browser is in front by a click on its tab, not by Ctrl+7 (now: $(Get-InFront $panes))"
}
# What UI Automation sees when the Harbor source doesn't come: whether the Asset browser is in front
# and the names of the source rows under "Sources", at most 10.
function Write-SourcesSeen {
    try {
        Write-Host "on the Harbor timeout, the Asset browser is $(Get-InFront (Get-PaneNames))"
        $list = Find-NameStarting 'Sources' $CT::List
        if (-not $list) { Write-Host 'on the Harbor timeout, UI Automation sees no "Sources" list'; return }
        $rows = @(Retry-Walk { $list.FindAll($TS::Descendants, (Prop $AE::ControlTypeProperty $CT::ListItem)) })
        $names = @($rows | Select-Object -First 10 | ForEach-Object { try { $_.Current.Name } catch { '?' } })
        Write-Host "on the Harbor timeout, the source rows UI Automation sees ($($rows.Count)): $(if ($names.Count) { $names -join ' | ' } else { 'none' })"
    } catch { Rethrow-Stretch $_; Write-Host "on the Harbor timeout, UI Automation couldn't be read: $_" }
}
# The names of the menus open in the app's windows: UI Automation's Menu elements (an LMenu's popup is
# Accessible.PopupMenu, named by its title). Qt leaves a closed menu, which isn't visible, out of the tree.
function Get-OpenMenuNames {
    $names = [System.Collections.Generic.List[string]]::new()
    foreach ($w in App-Windows) {
        $menus = Retry-Walk { $w.FindAll($TS::Descendants, (Prop $AE::ControlTypeProperty $CT::Menu)) }
        foreach ($m in $menus) { try { $names.Add($m.Current.Name) } catch { } }
    }
    return ,$names.ToArray()
}
# The app's context menus open a second after `press`, counted in UI Automation's tree (a Qt Quick
# menu raises no MenuOpened event): exactly one must be open.
function Check-MenuOpens([string]$key, [scriptblock]$press) {
    & $press
    Start-Sleep -Milliseconds 1000
    $menus = Get-OpenMenuNames
    Write-Host "$key`: $($menus.Count) menu(s) open in UI Automation's tree$(if ($menus.Count) { ': ' + ($menus -join ' | ') })"
    Check (Test-OneMenuOpen $menus) "$key opens one context menu ($($menus.Count) open)"
}
# The name of the element with the keyboard, when it is the app's ('' otherwise).
function Get-FocusName {
    try {
        $f = $AE::FocusedElement
        if ($f -and $f.Current.ProcessId -eq $script:app.Id) { return $f.Current.Name }
    } catch { }
    return ''
}
# lil-image on the test channel, and its main window once UI Automation sees it (the check's own window
# pumped meanwhile: Start-AppFrontHeld).
function Start-App {
    $script:app = Start-Process -FilePath $image -WorkingDirectory $root -PassThru
    $script:main = Wait-For { [System.Windows.Forms.Application]::DoEvents(); $AE::RootElement.FindFirst($TS::Children, (And (Prop $AE::ProcessIdProperty $script:app.Id) (Prop $AE::ControlTypeProperty $CT::Window))) } 40 'the lil-image window'
}
# The app's log lines so far (lil-image's own log, under the test channel's logs folder).
function Get-AppLogLines {
    $logs = Join-Path $root "local\LILITH-$channel\logs"
    return @(Get-ChildItem -LiteralPath $logs -Filter 'lil-image*.log' -ErrorAction SilentlyContinue | ForEach-Object { Get-Content -LiteralPath $_.FullName })
}
# The foreground locked (`on`) or unlocked: LockSetForegroundWindow's LSFW_LOCK and LSFW_UNLOCK. A lock
# that fails is said; it is never an error.
function Lock-Foreground([bool]$on) {
    if (-not [LilBrowserCheck.Win]::LockSetForegroundWindow($(if ($on) { 1 } else { 2 }))) {
        Write-Host "the foreground wasn't $(if ($on) { 'locked' } else { 'unlocked' }) (LockSetForegroundWindow refused)"
    }
}
# Windows' state of the main window on the Harbor timeout: minimised (IsIconic) and in front or not.
function Write-MainWindowState {
    $hwnd = [System.IntPtr]$script:main.Current.NativeWindowHandle
    $iconic = [LilBrowserCheck.Win]::IsIconic($hwnd)
    $front = (Get-RootWindow ([LilBrowserCheck.Win]::GetForegroundWindow())) -eq $hwnd
    Write-Host "on the Harbor timeout, Windows sees the main window as $(if ($iconic) { 'minimised' } else { 'not minimised' }) (IsIconic $iconic), and it is $(if ($front) { '' } else { 'not ' })the foreground window"
}
# The main window minimised, restored and brought to the front (ShowWindowAsync, so a stuck app can't
# hold the script; then Show-App). No input.
function Restore-MainWindow {
    Assert-InStretch
    $hwnd = [System.IntPtr]$script:main.Current.NativeWindowHandle
    [void][LilBrowserCheck.Win]::ShowWindowAsync($hwnd, 6)   # SW_MINIMIZE
    Start-Sleep -Seconds 1
    Assert-InStretch
    [void][LilBrowserCheck.Win]::ShowWindowAsync($hwnd, 9)   # SW_RESTORE
    Start-Sleep -Seconds 1
    Show-App
}
function Show-App {
    $hwnd = [System.IntPtr]$script:main.Current.NativeWindowHandle
    $end = (Get-Date).AddSeconds(240)
    while ($true) {
        Assert-InStretch
        [void][LilBrowserCheck.Win]::SetForegroundWindow($hwnd)
        Start-Sleep -Milliseconds 800
        if ((Get-WindowProcessId ([LilBrowserCheck.Win]::GetForegroundWindow())) -eq $script:app.Id) { return }
        if ((Get-Date) -gt $end) { throw 'the window didn''t get the front in 240 s' }
        Start-Sleep -Seconds 1
    }
}
# A window of this script's, in front: what another program would be.
function Show-Cover {
    Assert-InStretch
    $form = [System.Windows.Forms.Form]::new()
    $form.Text = 'browser-check: another program'
    $form.Width = 320
    $form.Height = 120
    $form.Show()
    $end = (Get-Date).AddSeconds(240)
    while ($true) {
        try { Assert-InStretch } catch { $form.Close(); $form.Dispose(); throw }
        [System.Windows.Forms.Application]::DoEvents()
        $form.Activate()
        [void][LilBrowserCheck.Win]::SetForegroundWindow($form.Handle)
        Start-Sleep -Milliseconds 500
        [System.Windows.Forms.Application]::DoEvents()
        if ([LilBrowserCheck.Win]::GetForegroundWindow() -eq $form.Handle) { return $form }
        if ((Get-Date) -gt $end) { $form.Close(); throw 'the check''s own window didn''t get the front in 240 s' }
    }
}
# A window as the app draws it (PrintWindow with PW_RENDERFULLCONTENT, so the pop-up on top isn't in
# it): `window`, a top-level window of the app's, by default the main window. Saved as `name` in
# -GrabDir; it must not be one flat colour.
function Save-Grab([string]$name, $window = $null) {
    Assert-InStretch
    if (-not $window) { $window = $script:main }
    $hwnd = [System.IntPtr]$window.Current.NativeWindowHandle
    if ($hwnd -eq [System.IntPtr]::Zero) { Fail "grab ${name}: the window has no handle"; return }
    $r = [LilBrowserCheck.Win+RECT]::new()
    [void][LilBrowserCheck.Win]::GetWindowRect($hwnd, [ref]$r)
    $bmp = [System.Drawing.Bitmap]::new([Math]::Max(1, $r.Right - $r.Left), [Math]::Max(1, $r.Bottom - $r.Top))
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    $ok = [LilBrowserCheck.Win]::PrintWindow($hwnd, $hdc, 2)
    $g.ReleaseHdc($hdc)
    $g.Dispose()
    New-Item -ItemType Directory -Force $GrabDir | Out-Null
    $path = Join-Path $GrabDir $name
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $colours = Get-SampledColours $bmp
    $bmp.Dispose()
    Check ($ok -and $colours -ge 8) "grab $name saved, not one flat colour ($colours colours sampled)"
}
# A step that fails alone: the run goes on to the next, except past the stretch's time.
function Step([string]$what, [scriptblock]$body) {
    Write-Host "-- $what"
    try { & $body } catch { Rethrow-Stretch $_; Fail "$what stopped: $_" }
}
function Close-App {
    if ($script:app -and -not $script:app.HasExited) {
        try {
            $wp = $null
            if ($script:main -and $script:main.TryGetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern, [ref]$wp)) { $wp.Close() }
            if (-not $script:app.WaitForExit(10000)) { Stop-Process -Id $script:app.Id -Force }
        } catch { Stop-Process -Id $script:app.Id -Force -ErrorAction SilentlyContinue }
    }
}
$VK_SPACE = 0x20
$VK_APPS = 0x5D

$script:app = $null
$script:main = $null
$script:libraries = $null
try {
    Enter-TestChannel
    Assert-ChannelFree
    # The fixture, through lil.
    $ws = Join-Path $root 'places\atelier'
    [void](Invoke-Lil @('workspace', 'init', $ws, '--default'))
    [void](Get-CorePid)
    [void](Invoke-Tool 'project.create' @{ project = 'harbor'; name = 'Harbor' })
    foreach ($i in 1..4) { New-FixturePng (Join-Path $root "pictures\take$i.png") $i }
    $takes = @(1..3 | ForEach-Object { Join-Path $root "pictures\take$_.png" })
    [void](Invoke-Tool 'asset.import' @{ project = 'harbor'; asset_id = 'lantern'; type = 'image'; files = $takes; mode = 'copy' })
    $buoy = Invoke-Tool 'asset.import' @{ project = 'harbor'; asset_id = 'buoy'; type = 'image'; files = @((Join-Path $root 'pictures\take4.png')); mode = 'copy' }
    Step 'fixture: buoy signed off as a version' {
        $sealed = Invoke-Tool 'asset.signoff' @{ project = 'harbor'; asset_id = 'buoy'; run_id = $buoy.structured.run_id; takes = @(1) }
        Check ([bool]$sealed.structured.version) "fixture: buoy is version $($sealed.structured.version)"
    }
    Step 'fixture: swatch Tidepool' {
        [void](Invoke-Tool 'resource.save' @{ kind = 'swatch'; id = 'tidepool'; name = 'Tidepool'; data = @{ colour = '#2f6f8f' }; scope = 'workspace' })
        Pass 'fixture: swatch Tidepool saved'
    }

    Assert-InStretch
    Start-AppFrontHeld
    Show-App
    [void](Wait-For { Find-NameStarting 'Core connection: Connected' } 40 'the connection')
    Pass 'lil-image is connected to the test core'

    Step 'Asset browser' {
        Show-Browser
        $harbor = try {
            $found = Wait-For { Find-NameStarting 'Harbor' $CT::ListItem } 15 'the Harbor source'
            Pass 'after the start with the front held, the Asset browser reads: Harbor is listed'
            $found
        } catch {
            Rethrow-Stretch $_
            Resolve-HarborTimeout $_
        }
        Click-Element $harbor
        [void](Wait-For { Find-NameStarting 'lantern' $CT::Row } 15 'the lantern tile')
        $script:tileSeen = $true
        Start-Sleep -Seconds 3
        Save-Grab '1-browser.png'
    }
    Step-NeedsTile 'Inspector' {
        Click-Element (Wait-For { Find-NameStarting 'lantern' $CT::Row } 10 'the lantern tile')
        Send-Keys '^8'
        Start-Sleep -Seconds 2
        Save-Grab '2-inspector.png'
    }
    Step 'Review' {
        Send-Keys '^9'
        Start-Sleep -Seconds 3
        Save-Grab '3-review.png'
    }
    Step 'Libraries' {
        Send-Keys '^0'
        $tidepool = Wait-For { Find-NameStarting 'Tidepool' } 15 'the Tidepool swatch'
        # Libraries has no dock area of its own, so Ctrl+0 opens it floating: the click goes to that
        # window, and the grab is of it.
        $script:libraries = Top-Window $tidepool
        Click-Element $tidepool $script:libraries
        Start-Sleep -Seconds 1
        $floating = $script:libraries.Current.NativeWindowHandle -ne $script:main.Current.NativeWindowHandle
        Write-Host "Libraries is $(if ($floating) { 'a floating window of its own' } else { 'docked in the main window' }); the grab is of that window"
        Save-Grab '4-libraries.png' $script:libraries
    }
    Step 'Libraries: the delete question from the keyboard' {
        $delete = Wait-For { Find-NameStarting 'Delete' $CT::Button } 10 'the Delete button'
        Assert-AppInFront
        $delete.SetFocus()
        Start-Sleep -Milliseconds 300
        Send-Keys ' '
        $question = Wait-For { Find-NameStarting 'Delete a resource' } 10 'the delete question'
        Start-Sleep -Milliseconds 500
        $focus = Get-FocusName
        Check ($focus -eq 'Cancel') "the delete question opens with the keyboard on Cancel (on '$focus')"
        Save-Grab '5-libraries-delete.png' (Top-Window $question)
        Send-Keys '{ESC}'
        Start-Sleep -Milliseconds 500
        Assert-Gone 'Delete a resource' 'Escape closes the delete question'
        $focus = Get-FocusName
        Check ($focus -eq 'Delete') "the keyboard goes back to Delete (on '$focus')"
    }
    Step 'Libraries out of the way of the browser steps' {
        # The Libraries step may have stopped before it found the window: find it here.
        if (-not $script:libraries) { try { $script:libraries = Top-Window (Find-NameStarting 'Tidepool') } catch { } }
        $h = if ($script:libraries) { $script:libraries.Current.NativeWindowHandle } else { 0 }
        if ($h -ne 0 -and $h -ne $script:main.Current.NativeWindowHandle) {
            $wp = $null
            if (-not $script:libraries.TryGetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern, [ref]$wp)) { throw 'the Libraries window has no Close' }
            $wp.Close()
            [void](Wait-For { if (-not [LilBrowserCheck.Win]::IsWindowVisible([System.IntPtr]$h)) { $true } } 10 'the Libraries window to close')
            Pass 'the floating Libraries window is closed'
        }
        Show-App
    }
    Step-NeedsTile 'Asset browser: the context menu from the keyboard' {
        Show-Browser
        Click-Element (Wait-For { Find-NameStarting 'lantern' $CT::Row } 10 'the lantern tile')
        Check-MenuOpens 'the Menu key' { Press-Key $VK_APPS }
        Send-Keys '{ESC}'
        Start-Sleep -Milliseconds 500
        Assert-Gone 'Open in Review' 'Escape closes the menu the Menu key opened' -Exact
        Check-MenuOpens 'Shift+F10' { Send-Keys '+{F10}' }
        Send-Keys '{ESC}'
        Start-Sleep -Milliseconds 500
        Assert-Gone 'Open in Review' 'Escape closes the menu Shift+F10 opened' -Exact
    }
    Step-NeedsTile 'Asset browser: a press on another control while the menu is open' {
        Click-Element (Wait-For { Find-NameStarting 'lantern' $CT::Row } 10 'the lantern tile')
        Press-Key $VK_APPS
        [void](Wait-For { Find-NameStarting 'Open in Review' $CT::MenuItem } 5 'the context menu')
        $search = Wait-For { Find-NameStarting 'Search assets' } 10 'the search field'
        Click-Element $search
        Start-Sleep -Milliseconds 500
        Assert-Gone 'Open in Review' 'the press closes the menu' -Exact
        $focus = Get-FocusName
        Check ($focus -like 'Search assets*') "the keyboard is on the control pressed (on '$focus')"
    }
    Step-NeedsTile 'Asset browser: Space held, then another window in front' {
        Click-Element (Wait-For { Find-NameStarting 'lantern' $CT::Row } 10 'the lantern tile')
        Assert-FocusOnTile
        Assert-AppInFront
        [LilBrowserCheck.Win]::keybd_event($VK_SPACE, 0, 0, [System.UIntPtr]::Zero)
        $cover = $null
        try {
            [void](Wait-For { Find-NameStarting 'Quick look of' } 5 'quick look')
            Pass 'Space held opens quick look'
            $cover = Show-Cover
            Start-Sleep -Seconds 1
            Assert-Gone 'Quick look of' 'another window in front ends the hold: quick look is gone'
        } finally {
            # The release goes whatever window is in front: a key left down would be worse.
            [LilBrowserCheck.Win]::keybd_event($VK_SPACE, 0, 2, [System.UIntPtr]::Zero)
            if ($cover) { $cover.Close(); $cover.Dispose() }
        }
        Show-App
        Start-Sleep -Milliseconds 500
        Assert-Gone 'Quick look of' 'back in front, quick look stays closed'
    }
    Step-NeedsTile 'the keyboard after another window and back' {
        Click-Element (Wait-For { Find-NameStarting 'lantern' $CT::Row } 10 'the lantern tile')
        Assert-FocusOnTile
        $before = Get-FocusName
        $cover = Show-Cover
        Start-Sleep -Seconds 1
        $cover.Close()
        $cover.Dispose()
        Show-App
        Start-Sleep -Milliseconds 800
        $after = Get-FocusName
        Check ($before -ne '' -and $after -eq $before) "the keyboard comes back to the control it was on ('$before', now '$after')"
    }
    Step 'the core stopped with the thumbnails in view' {
        Show-App
        Show-Browser
        [void](Wait-For { Find-NameStarting 'lantern' $CT::Row } 10 'the lantern tile')
        $first = Get-CorePid
        [void](Invoke-LilTimed @('core', 'stop', '--timeout-secs', '20'))
        $gone = Wait-For { $e = Find-NameStarting 'Core connection: '; if ($e -and -not $e.Current.Name.StartsWith('Core connection: Connected')) { $e } } 30 'the top bar to say the core is gone'
        Write-Host "the top bar: $($gone.Current.Name)"
        Pass 'the top bar says the core is gone'
        Check ($null -ne (Find-NameStarting 'lantern' $CT::Row)) 'the tiles stay'
        Save-Grab '6-browser-core-stopped.png'
        [void](Wait-For { Find-NameStarting 'Core connection: Connected' } 60 'a core back')
        $second = Get-CorePid
        Check ($second -gt 0 -and $second -ne $first) "the app gets a core back (pid $first, then $second)"
    }
} catch {
    Fail "the browser check stopped: $_"
} finally {
    try { Close-App } catch { Fail "cleanup: closing lil-image: $_" }
    # Every run, passed or failed: the app's and the core's logs, before the root goes.
    try { $script:keptLogs = Save-RunLogs (Join-Path $root "local\LILITH-$channel\logs") $DiagDir } catch { Write-Host "the diagnostics weren't saved: $_" }
    try { Exit-TestChannel } catch { Fail "cleanup: $_" }
    try { Set-Content -LiteralPath $state -Value 'done' } catch { Write-Host "note: the pop-up wasn't told: $_" }
}

Write-Host ''
$results | ForEach-Object { Write-Host $_ }
Write-Host "grabs in $(Hide-Paths $GrabDir)"
# Task 38, part 5: whether a QML Timer stalled, and whether a panel wasn't shown, passed or failed.
$marks = Get-LogMarks $script:keptLogs
Write-Host "the kept logs' qml_timer_stall and panel_not_shown lines: $($marks.Count)"
$marks | ForEach-Object { Write-Host $_ }
Write-Host ("{0} passed, {1} failed" -f ($results.Count - $failures.Count), $failures.Count)
exit ([int]($failures.Count -gt 0))
