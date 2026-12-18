<#
.SYNOPSIS
  What the hands-off checks in this folder share (confirm-check, top-bar-check, usage-export-check,
  home-check, diagnostics-check, settings-check). Not run by itself: each check dot-sources it.

.DESCRIPTION
  The caller has, in its own scope, `$lil` (the deployed lil.exe), `$root` (its temporary test root),
  `$Repo`, and `Fail`, which these functions use.

  - Invoke-LilTimed: every `lil` call, with a limit. A hung core can't freeze the pop-up's blue cue or
    hang the cleanup.
  - Start-Stretch and Assert-InStretch: the deadline that keeps a check inside the hands-off pop-up's cap,
    so no input is sent after the pop-up has said the PC is free.
  - Retry-Walk: UI Automation can throw for a whole walk while the tree moves.
  - Hide-Paths and Copy-MaskedLogs: a failure's copy of the app's logs, without this PC's paths.
  - Get-ChannelPipes: a test channel already served by a core or an app.
  - Assert-PipeFree: after a cleanup, the channel's pipe is not served any more.
  - Assert-Gone: a UI Automation element is gone, proved over three whole walks. It needs the caller's
    `App-Windows`, `$TS`, `Check` and the Windows UI Automation types.
  - The Point and note section at the end, shared by notes-check.ps1 and notes-canary.ps1 only: the
    test channel, the input guards and keys, the pop-up's start and the UI Automation lookups. The
    other checks define their own functions of these names after dot-sourcing this file, so theirs win.
#>

# A `lil` call with a limit. ProcessStartInfo with ArgumentList keeps each argument (the JSON ones)
# whole, and its exit code is the caller's to read. Output is read as it comes, so a full pipe can't
# stop the call. Past the limit the process is killed and the call fails and throws. The working
# folder is the shell's current location, which is where `lil` looks for a workspace.
# Returns {ExitCode, Output}: stdout then stderr, as lines.
function Invoke-LilTimed([string[]]$a, [int]$timeoutMs = 30000) {
    $call = 'lil ' + ((@($a) | Where-Object { $_ -notlike '{*' } | Select-Object -First 3) -join ' ')
    $psi = [System.Diagnostics.ProcessStartInfo]::new($lil)
    foreach ($x in $a) { $psi.ArgumentList.Add($x) }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.WorkingDirectory = (Get-Location -PSProvider FileSystem).ProviderPath
    $p = [System.Diagnostics.Process]::Start($psi)
    try {
        $out = $p.StandardOutput.ReadToEndAsync()
        $err = $p.StandardError.ReadToEndAsync()
        if (-not $p.WaitForExit($timeoutMs)) {
            try { $p.Kill() } catch { }
            # The call's arguments can hold this PC's paths.
            $message = Hide-Paths "$call timed out"
            Fail $message
            throw $message
        }
        # A core started by this call can keep the pipes open after the call has ended: don't wait for ever.
        $text = ''
        foreach ($t in $out, $err) { if ($t.Wait(5000)) { $text += $t.Result } }
        $lines = @($text -split "`r?`n")
        if ($lines[-1] -eq '') { $lines = @($lines | Select-Object -SkipLast 1) }
        return [pscustomobject]@{ ExitCode = $p.ExitCode; Output = $lines }
    } finally { $p.Dispose() }
}

# The deadline: set when the pop-up shows, `capSec` less 30 s on. Every real key and click goes through
# a guard that calls Assert-InStretch, and so do the waits, so a step with no wait in it stops as well.
# It is counted on the UTC clock, as the pop-up counts its cap, so a change of the local clock can't move it.
# After it, nothing reaches the desktop: no key, no click, no focus change and no cursor move, so every
# SetForegroundWindow, SetFocus and SetCursorPos of a check is preceded by Assert-InStretch.
$script:stopAt = $null
function Start-Stretch([int]$capSec) { $script:stopAt = [DateTime]::UtcNow.AddSeconds($capSec - 30) }
function Assert-InStretch {
    if ($null -ne $script:stopAt -and [DateTime]::UtcNow -gt $script:stopAt) { throw "out of the stretch's time" }
}
# First thing in a catch that goes on after a failed wait: the stretch error is not a failed wait.
function Rethrow-Stretch($err) {
    if ("$err" -like "out of the stretch's time*") { throw "out of the stretch's time" }
}

# UI Automation can throw for a whole walk while the tree moves: walk again, a few times.
function Retry-Walk([scriptblock]$walk) {
    for ($i = 0; ; ++$i) {
        try { return (& $walk) } catch {
            if ($i -ge 4) { throw }
            Write-Host "walk retry $($i + 1) of 4: $($_.Exception.Message)"
            Start-Sleep -Milliseconds 100
        }
    }
}

# What a dump holds of this PC's paths, masked: the temporary root, the repository and the profile
# folder, in each separator the app writes them in.
function Hide-Paths([string]$text) {
    foreach ($pair in @(@($root, '<root>'), @($Repo, '<repo>'), @($env:USERPROFILE, '%USERPROFILE%'))) {
        if (-not $pair[0]) { continue }
        foreach ($form in @($pair[0], $pair[0].Replace('\', '/'), $pair[0].Replace('\', '\\'))) {
            $text = [regex]::Replace($text, [regex]::Escape($form), $pair[1], [System.Text.RegularExpressions.RegexOptions]::IgnoreCase)
        }
    }
    return $text
}

# The files under `from` copied into the new folder `to`, each through Hide-Paths. The app has its log
# open for appending: it is read shared. Nothing is deleted, and nothing nests under a folder of its name.
function Copy-MaskedLogs([string]$from, [string]$to) {
    New-Item -ItemType Directory -Force $to | Out-Null
    $base = (Resolve-Path -LiteralPath $from).Path.TrimEnd('\')
    foreach ($f in Get-ChildItem -LiteralPath $from -Recurse -File -Force) {
        $dest = Join-Path $to $f.FullName.Substring($base.Length + 1)
        New-Item -ItemType Directory -Force (Split-Path -Parent $dest) | Out-Null
        $s = [IO.File]::Open($f.FullName, 'Open', 'Read', 'ReadWrite,Delete')
        try { $text = [IO.StreamReader]::new($s).ReadToEnd() } finally { $s.Dispose() }
        [IO.File]::WriteAllText($dest, (Hide-Paths $text), [Text.UTF8Encoding]::new($false))
    }
}

# A run's own folder name for what a failure leaves in -DiagDir.
$script:runStamp = (Get-Date).ToUniversalTime().ToString('yyyyMMdd-HHmmss')

# The pipes of a core or an app serving `channel`, from this deploy or another. They are listed, not
# asked: another deploy's core makes `lil --no-start status` fail as if there were none.
function Get-ChannelPipes([string]$channel) {
    return @([System.IO.Directory]::GetFiles('\\.\pipe\') | Where-Object { $_ -like "*-$channel" })
}

# `prefix` is gone from the app's windows: three whole walks 300 ms apart, each holding a 'Core
# connection: ' element (so the walk saw the top bar, and an empty walk can't pass) and none whose name
# starts with `prefix`. With -Exact the name is `prefix` itself.
function Assert-Gone([string]$prefix, [string]$what, [switch]$Exact) {
    $why = ''
    for ($i = 0; $i -lt 3 -and -not $why; ++$i) {
        if ($i -gt 0) { Start-Sleep -Milliseconds 300 }
        $sawBar = $false
        $found = $false
        foreach ($w in App-Windows) {
            $all = Retry-Walk { $w.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) }
            foreach ($e in $all) {
                try { $name = $e.Current.Name } catch { continue }
                if ($name.StartsWith('Core connection: ')) { $sawBar = $true }
                if ($(if ($Exact) { $name -ceq $prefix } else { $name.StartsWith($prefix) })) { $found = $true }
            }
        }
        if (-not $sawBar) { $why = "walk $($i + 1) saw no 'Core connection: ' element, so it proves nothing" }
        elseif ($found) { $why = "walk $($i + 1) still has it" }
    }
    Check (-not $why) $(if ($why) { "$what ($why)" } else { $what })
}

# At the end of a cleanup of a channel that was this run's: no core or app serves its pipe any more. A core
# that hung before any `status` answered is never recorded, so it can only be found this way. The pipe
# can take a moment to go after the core has exited.
function Assert-PipeFree([string]$channel) {
    for ($i = 0; $i -lt 20 -and (Get-ChannelPipes $channel).Count -gt 0; ++$i) { Start-Sleep -Milliseconds 250 }
    if ((Get-ChannelPipes $channel).Count -gt 0) { Fail "cleanup: the test channel's pipe is still served" }
}

# --- Point and note: notes-check.ps1 and notes-canary.ps1 ---------------------------------------
# Besides the above, the caller has `$channel` (its test channel, `test-<id>`), `$Deploy` (the deploy
# folder lil.exe and lil-image.exe are in), `$corePids` (a HashSet[int] of the test cores seen),
# `$DryRun`, and, once the app runs, `$script:app` (its process) and `$script:main` (its window's
# UI Automation element).

# The test channel, first, before anything that can throw: every `lil` from here on is on it.
function Enter-TestChannel {
    $env:LIL_CHANNEL = $channel
    $env:LIL_TEST_ROOT = $root
    New-Item -ItemType Directory $root | Out-Null
    foreach ($s in 'roaming', 'local', 'profile', 'places', 'pictures') { New-Item -ItemType Directory (Join-Path $root $s) | Out-Null }
    Set-Location -LiteralPath $root
}
function Invoke-Lil([string[]]$a, [int]$timeoutMs = 30000) {
    $r = Invoke-LilTimed $a $timeoutMs
    if ($r.ExitCode -ne 0) { throw "lil $(($a | Select-Object -First 2) -join ' ') exited $($r.ExitCode): $($r.Output -join ' ')" }
    return ($r.Output -join "`n")
}
# The running test core's PID, from its own hello (recorded), or 0 with none.
function Get-CorePid {
    $r = Invoke-LilTimed @('--no-start', 'status')
    if ($r.ExitCode -ne 0) { return 0 }
    $m = [regex]::Match(($r.Output -join "`n"), 'pid (\d+), channel (\S+?)\)')
    if (-not $m.Success -or $m.Groups[2].Value -cne $channel) { return 0 }
    $id = [int]$m.Groups[1].Value
    [void]$corePids.Add($id)
    return $id
}
function Test-OurCore([int]$id) {
    $p = Get-Process -Id $id -ErrorAction SilentlyContinue
    return ($p -and $p.ProcessName -eq 'lil-core' -and $p.Path -and $p.Path.StartsWith($Deploy, [StringComparison]::OrdinalIgnoreCase))
}
# The test cores stopped (only PIDs recorded here), the channel's registry keys, temporary root and Qt
# cache folder removed; each leftover is a failure.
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

# The hands-off pop-up (hands-off.ps1), started detached; returns once it is on screen, with the
# stretch's deadline set, then waits out its 10 s of warning. Returns its state file: write 'done' to it
# when the input is over.
function Start-HandsOff([string]$what, [int]$runSec, [int]$capSec) {
    $state = Join-Path ([IO.Path]::GetTempPath()) ("lil-{0}-{1}.state" -f $channel, $PID)
    $psi = [System.Diagnostics.ProcessStartInfo]::new((Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'))
    foreach ($a in '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $Repo 'tools\sandbox\hands-off.ps1'),
                   '-What', $what, '-WarnSec', '10', '-RunSec', [string]$runSec,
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
    # From here no input goes after the pop-up's cap less 30 s.
    Start-Stretch $capSec
    Start-Sleep -Seconds 10
    return $state
}

# --- Windows and input ---------------------------------------------------------------------------
function Add-WindowInput {
    if (-not ('LilNotesCheck.Win' -as [type])) {
        Add-Type -Namespace LilNotesCheck -Name Win -MemberDefinition @'
public struct POINT { public int X; public int Y; }
public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
[DllImport("user32.dll")] public static extern System.IntPtr WindowFromPoint(POINT point);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr hwnd);
[DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr hwnd, int cmd);
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, System.UIntPtr extra);
[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr hwnd, out uint processId);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, System.UIntPtr extra);
[DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr hwnd, out RECT rect);
[DllImport("user32.dll")] public static extern bool PrintWindow(System.IntPtr hwnd, System.IntPtr hdc, uint flags);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
'@
    }
    Add-Type -AssemblyName System.Windows.Forms
}
function Get-WindowProcessId([System.IntPtr]$hwnd) {
    [uint32]$owner = 0
    [void][LilNotesCheck.Win]::GetWindowThreadProcessId($hwnd, [ref]$owner)
    return [int]$owner
}
function Assert-AppInFront {
    Assert-InStretch
    for ($i = 0; $i -lt 5; ++$i) {
        if ((Get-WindowProcessId ([LilNotesCheck.Win]::GetForegroundWindow())) -eq $script:app.Id) { return }
        Start-Sleep -Milliseconds 200
    }
    throw 'no input sent: another program''s window is in front'
}
function Assert-AppAt([int]$x, [int]$y) {
    Assert-InStretch
    $point = [LilNotesCheck.Win+POINT]::new()
    $point.X = $x
    $point.Y = $y
    if ((Get-WindowProcessId ([LilNotesCheck.Win]::WindowFromPoint($point))) -ne $script:app.Id) {
        throw "no input sent: another program's window is at $x,$y"
    }
}
# The guards, with no input: a process that owns no window is never in front or under a point, and
# past the stretch's deadline they stop before looking.
function Test-InputGuards {
    $script:app = [pscustomobject]@{ Id = -1 }
    $refused = 0
    try { Assert-AppInFront } catch { if ("$_" -like 'no input sent*') { ++$refused } }
    try { Assert-AppAt 0 0 } catch { if ("$_" -like 'no input sent*') { ++$refused } }
    $script:stopAt = [DateTime]::UtcNow.AddSeconds(-1)
    $late = 0
    foreach ($guard in { Assert-AppInFront }, { Assert-AppAt 0 0 }, { Send-Keys '{ESC}' }, { Point-At 0 0 }, { Click-Here }) {
        try { & $guard } catch { if ("$_" -like "out of the stretch's time*") { ++$late } }
    }
    $script:stopAt = $null
    $script:app = $null
    Check ($refused -eq 2) "self-test: the guards refuse a window that isn't the app's ($refused of 2)"
    Check ($late -eq 5) "self-test: past the stretch's deadline no input goes ($late of 5)"
}
# Keys through SendKeys, to the app only, while it is in front.
function Send-Keys([string]$keys) {
    Assert-AppInFront
    [System.Windows.Forms.SendKeys]::SendWait($keys)
    Start-Sleep -Milliseconds 300
}
# The pointer moved onto (x, y), with the app in front and under the point: from a few pixels to the
# left, so the window sees a move onto the part (the picker hovers on moves only).
function Point-At([int]$x, [int]$y) {
    Assert-AppInFront
    Assert-AppAt ($x - 6) $y
    Assert-AppAt $x $y
    [void][LilNotesCheck.Win]::SetCursorPos($x - 6, $y)
    Start-Sleep -Milliseconds 150
    Assert-InStretch
    [void][LilNotesCheck.Win]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 400
}
# A real click where the pointer is, with the app in front and under it.
function Click-Here {
    Assert-AppInFront
    $p = [System.Windows.Forms.Cursor]::Position
    Assert-AppAt $p.X $p.Y
    [LilNotesCheck.Win]::mouse_event(2, 0, 0, 0, [System.UIntPtr]::Zero)
    [LilNotesCheck.Win]::mouse_event(4, 0, 0, 0, [System.UIntPtr]::Zero)
    Start-Sleep -Milliseconds 400
}
function Element-Centre($e) {
    $r = $e.Current.BoundingRectangle
    return @([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2))
}
function Click-Element($e) {
    $c = Element-Centre $e
    Point-At $c[0] $c[1]
    Click-Here
}

# --- UI Automation -------------------------------------------------------------------------------
# Physical pixels for UI Automation's rectangles, the cursor and the grabs alike; `$AE`, `$TS` and `$CT`.
function Use-Automation {
    [void][LilNotesCheck.Win]::SetProcessDPIAware()
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms
    $script:AE = [System.Windows.Automation.AutomationElement]
    $script:TS = [System.Windows.Automation.TreeScope]
    $script:CT = [System.Windows.Automation.ControlType]
}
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
# The name of the element with the keyboard, when it is the app's ('' otherwise).
function Get-FocusName {
    try {
        $f = $AE::FocusedElement
        if ($f -and $f.Current.ProcessId -eq $script:app.Id) { return $f.Current.Name }
    } catch { }
    return ''
}
function Show-App {
    $hwnd = [System.IntPtr]$script:main.Current.NativeWindowHandle
    $end = (Get-Date).AddSeconds(60)
    while ($true) {
        Assert-InStretch
        # Windows lets a process bring a window to the front only if it had the last input. A
        # tap of Alt (down, up) is that input, so the call is allowed even when the owner last
        # clicked another window.
        [LilNotesCheck.Win]::keybd_event(0x12, 0, 0, [System.UIntPtr]::Zero)
        [LilNotesCheck.Win]::keybd_event(0x12, 0, 2, [System.UIntPtr]::Zero)
        [void][LilNotesCheck.Win]::ShowWindow($hwnd, 5)
        [void][LilNotesCheck.Win]::SetForegroundWindow($hwnd)
        Start-Sleep -Milliseconds 800
        if ((Get-WindowProcessId ([LilNotesCheck.Win]::GetForegroundWindow())) -eq $script:app.Id) { return }
        if ((Get-Date) -gt $end) { throw 'the window didn''t get the front in 60 s' }
        Start-Sleep -Seconds 1
    }
}
# The deployed lil-image started on the test channel, its window found and brought to the front, and
# connected to the test core.
function Start-App {
    Assert-InStretch
    $script:app = Start-Process -FilePath (Join-Path $Deploy 'lil-image.exe') -WorkingDirectory $root -PassThru
    $script:main = Wait-For { $AE::RootElement.FindFirst($TS::Children, (And (Prop $AE::ProcessIdProperty $script:app.Id) (Prop $AE::ControlTypeProperty $CT::Window))) } 40 'the lil-image window'
    Show-App
    [void](Wait-For { Find-NameStarting 'Core connection: Connected' } 40 'the connection')
}
# Ctrl+Shift+N, the pointer on the top bar's app name, and a click on it: the note box opens. The
# pointer is left on the part, so the caller can grab the outline before the click with -Before.
function Point-AtAppName([scriptblock]$Before = $null) {
    $appName = Wait-For { Find-NameStarting 'App: ' } 10 'the top bar''s app name'
    $at = Element-Centre $appName
    Send-Keys '^+n'
    Point-At $at[0] $at[1]
    if ($Before) { & $Before }
    Click-Here
    return (Wait-For { Find-NameStarting 'Note text' } 10 'the note box')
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
