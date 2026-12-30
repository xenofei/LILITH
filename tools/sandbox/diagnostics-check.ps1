<#
.SYNOPSIS
  The hands-off check of the Diagnostics panel's bundle export, Backups, a link to a finding and a
  frozen interface in the deployed lil-image (ARCH-121, ARCH-122, APP-133, APP-134, APP-020, QA-109),
  in one stretch, usually 1 to 2 minutes, longer if Windows holds the front, 10 at most:
    pwsh -NoProfile -File tools/sandbox/diagnostics-check.ps1 [-DryRun]

.DESCRIPTION
  1. The hands-off pop-up (tools/sandbox/hands-off.ps1: 10 s of warning, then a countdown).
  2. A test channel under a new temporary root (LIL_CHANNEL=test-diagcheck, LIL_TEST_ROOT): the
     deployed lil-image starts on it, with its own test-channel core, and is driven through UI
     Automation. Its dock tab (else Ctrl+6) opens Diagnostics, and then:
       (a) "Export diagnostics bundle" opens the bundle's preview (QA-121), "Save…" its save
           step, and "Choose a file…" the save dialog ("Save the diagnostics bundle"): the
           ComboBox window under
           FileTypeControlHost (UI Automation shows that host with nothing under it on this Windows
           build) shows *.zip; if no text can be read there, the filter counts as NOT CHECKED,
           neither a pass nor a failure, and tst_diagnostics_bundle is what checks it. The file name box
           (id 1001 under FileNameControlHost; the address bar has another 1001) reads empty, which
           counts only once a probe typed into it reads back the same way, and a box that can't be
           found or read fails, with its shape (no names or values) in the output and in -DiagDir.
           Cancel makes no bundle, checked on disk in the core's folder (its files: the preview is a
           folder there) and in the folder the file would go to;
       (b) a save to <temp>\out\bundle.zip: "Choose a file…" again, then the save step's "Save":
           the file is a valid ZIP with the bundle's entries, nothing is left beside it, and the
           core wrote no bundle into its own folder (it writes the zip where you pick);
       (c) "Show in Explorer": an Explorer window opens on that temporary folder with the file
           selected, found through the shell's window list by its folder alone, and only that
           window is closed. If it can't be told apart safely, nothing is closed and the run says
           so;
       (d) "Open Backups" on the real windows platform: the Backups panel opens in a window of its own,
           which stays until the app closes, and its empty state shows;
       (e) a link to a finding, which is what a notification's click starts: with the Hardware panel in
           front of Diagnostics, the deployed lil-image is started a second time with
           lil-test-diagcheck:diagnostics/F-000000. The second process must end by itself with exit
           code 0 (it opens no window), Diagnostics must be in front of its tabs again, and it must say
           that the finding is no longer kept. The app's main window must have the front; if the app's
           log says Windows refused it, its taskbar button flashes and that part counts as NOT CHECKED.
           No notification is shown, and the step registers nothing with Windows;
       (f) a frozen interface: the GUI thread of that lil-image is suspended for 7 s and resumed. The
           app's windows don't answer or redraw meanwhile, and Windows may dim them and add "Not
           responding" to their titles. Then Diagnostics must list the finding "A LILITH app's window didn't respond for
           more than 5 seconds.", which the app's stall watcher reports from its own thread. The
           finding is in the test channel's data, which the cleanup removes.
     Then the app's log is read for QML errors from these panels.
  On a failure, the app's UIA tree and the test channel's logs go to -DiagDir first. The tree holds
  no name from a dialog's file list, navigation pane, address bar or breadcrumb.
  3. lil-image is closed, the test core stopped (`lil core stop`, then by the PID that
     `lil --no-start status` gave on the test channel, and only if it runs from this deploy folder),
     the test channel's registry keys, temporary root and Qt cache folder
     (%LOCALAPPDATA%\LILITH-test-diagcheck) removed, and the pop-up told it is done. Exit 0 only when
     no check failed, and the cleanup too; the summary counts what wasn't checked apart from what
     passed.

  It refuses to start if a pipe of the test channel is there (a core or an app already serves it,
  whichever deploy's), and then stops nothing: that core isn't this run's, and the app would attach
  to it. It never touches the real stable or dev channel or their registrations: the cleanup does
  nothing unless LIL_CHANNEL is this script's test channel. Every `lil` call is limited to 30 s
  (sandbox-common.ps1's Invoke-LilTimed), and no input or wait goes on past the pop-up's cap less
  30 s: the run stops with "out of the stretch's time" and cleans up.
  No key or press is sent unless the foreground window, and the window under the target's point, are
  lil-image's (the run fails instead).

  How the freeze in (f) always ends. A hidden helper process, not this script, suspends the thread, waits
  and resumes it in its own `finally`, so the thread is released on time also when this script fails, is
  stopped or is killed. The helper suspends nothing unless the thread is the app's and the freeze ends
  before the pop-up's cap less 30 s; this script doesn't start it with under 15 s left to that. It
  is ended if it runs for 15 s, and whatever happened to it, this script then resumes the thread until its
  suspend count is 0, and fails if there was anything left to resume. What remains: if this script has
  been killed and then the helper is ended too within those 7 s, the window stays frozen until lil-image
  is ended in Task Manager (its data is the test channel's). Ending this script's whole process tree
  ends lil-image with it.
  A killed script cleans nothing else up: the lil-image, its core, the temporary root and the registry
  keys stay, and the next run refuses to start until that lil-image and core are ended.

  Windows' own history stays outside the test channel, and it is left alone: the save dialog's (ComDlg32
  under the user's registry) gains an entry for the saved file (OpenSavePidlMRU) and one naming
  lil-image.exe (CIDSizeMRU), and it may gain one for the last folder (LastVisitedPidlMRU), as Explorer's
  folder views may for the temporary folder. Windows writes them, and this script doesn't clean the
  user's registry.

  -DryRun does the disk checks' self-test, the freeze's on a hidden cmd.exe of its own (a normal release,
  one when this script fails meanwhile, one when the helper is ended, one when this script is killed), the
  texts and the time (d), (e) and (f) rely on against the source, and a bundle from the test core through
  `lil call`, with the same cleanup: no pop-up, no lil-image, no window.
#>
param(
    # The repository whose build/dev/deploy is checked: by default this script's own.
    [string]$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path,
    [string]$Deploy = '',
    # Where a failed run leaves the app's UIA tree and the logs: by default build\dev\diagnostics-check.
    [string]$DiagDir = '',
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
if (-not $Deploy) { $Deploy = Join-Path $Repo 'build\dev\deploy' }
if (-not $DiagDir) { $DiagDir = Join-Path $Repo 'build\dev\diagnostics-check' }
$lil = Join-Path $Deploy 'lil.exe'
$image = Join-Path $Deploy 'lil-image.exe'
$coreExe = Join-Path $Deploy 'lil-core.exe'
$results = [System.Collections.Generic.List[string]]::new()
$failures = [System.Collections.Generic.List[string]]::new()
$notChecked = [System.Collections.Generic.List[string]]::new()
function Not-Checked([string]$what) { $what = Hide-Paths $what; $notChecked.Add($what); $results.Add("NOT CHECKED $what"); Write-Host "NOT CHECKED $what" }
function Write-Summary { Write-Host ("{0} passed, {1} failed, {2} not checked" -f ($results.Count - $failures.Count - $notChecked.Count), $failures.Count, $notChecked.Count) }
function Pass([string]$what) { $what = Hide-Paths $what; $results.Add("PASS $what"); Write-Host "PASS $what" }
function Fail([string]$what) { $what = Hide-Paths $what; $failures.Add($what); $results.Add("FAIL $what"); Write-Host "FAIL $what" }
function Check([bool]$ok, [string]$what) { if ($ok) { Pass $what } else { Fail $what } }
# Invoke-LilTimed, the stretch's deadline, Retry-Walk and the masked log copy.
. (Join-Path $PSScriptRoot 'sandbox-common.ps1')
Add-Type -AssemblyName System.IO.Compression.FileSystem
if (-not ('LilDiagCheck.Win' -as [type])) {
    Add-Type -Namespace LilDiagCheck -Name Win -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr hwnd);
[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern System.IntPtr WindowFromPoint(POINT point);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr hwnd, out uint processId);
[DllImport("user32.dll")] public static extern bool IsWindow(System.IntPtr hwnd);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern System.IntPtr FindWindowExW(System.IntPtr parent, System.IntPtr after, string cls, string title);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(System.IntPtr hwnd, System.Text.StringBuilder name, int size);
[DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageTimeoutW")] public static extern System.IntPtr SendText(System.IntPtr hwnd, uint msg, System.IntPtr wParam, System.Text.StringBuilder lParam, uint flags, uint timeoutMs, out System.IntPtr result);
[DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageTimeoutW")] public static extern System.IntPtr SendValue(System.IntPtr hwnd, uint msg, System.IntPtr wParam, System.IntPtr lParam, uint flags, uint timeoutMs, out System.IntPtr result);
// The first window of class `cls` under `parent`, at any depth, else zero.
public static System.IntPtr FindUnder(System.IntPtr parent, string cls) {
    System.IntPtr child = System.IntPtr.Zero;
    while ((child = FindWindowExW(parent, child, null, null)) != System.IntPtr.Zero) {
        var name = new System.Text.StringBuilder(256);
        GetClassNameW(child, name, name.Capacity);
        if (string.Equals(name.ToString(), cls, System.StringComparison.OrdinalIgnoreCase)) return child;
        System.IntPtr under = FindUnder(child, cls);
        if (under != System.IntPtr.Zero) return under;
    }
    return System.IntPtr.Zero;
}
'@
}
# What a window of a standard control holds, through WM_GETTEXT, and whether it answered: {ok, text}.
# An answer of no text is ok; a window that doesn't answer or isn't there is not. It sends no input.
function Get-NativeText([System.IntPtr]$hwnd) {
    $none = [pscustomobject]@{ ok = $false; text = '' }
    if ($hwnd -eq [System.IntPtr]::Zero -or -not [LilDiagCheck.Win]::IsWindow($hwnd)) { return $none }
    $abortIfHung = [uint32]2
    $out = [System.IntPtr]::Zero
    $sent = [LilDiagCheck.Win]::SendValue($hwnd, [uint32]0x000E, [System.IntPtr]::Zero, [System.IntPtr]::Zero, $abortIfHung, [uint32]2000, [ref]$out)
    if ($sent -eq [System.IntPtr]::Zero) { return $none }
    $buffer = [System.Text.StringBuilder]::new([Math]::Min(4096, $out.ToInt64() + 1))
    $sent = [LilDiagCheck.Win]::SendText($hwnd, [uint32]0x000D, [System.IntPtr]::new($buffer.Capacity), $buffer, $abortIfHung, [uint32]2000, [ref]$out)
    if ($sent -eq [System.IntPtr]::Zero) { return $none }
    return [pscustomobject]@{ ok = $true; text = $buffer.ToString() }
}

# --- The freeze of (f) -----------------------------------------------------------------------------
# Loaded here and, from this text, by the helper (Windows PowerShell 5.1, so C# 5).
$freezeSource = @'
using System;
using System.Runtime.InteropServices;
using System.Threading;
namespace LilDiagCheck {
    public static class Freeze {
        [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint access, bool inherit, uint threadId);
        [DllImport("kernel32.dll")] static extern uint GetProcessIdOfThread(IntPtr thread);
        [DllImport("kernel32.dll")] static extern uint SuspendThread(IntPtr thread);
        [DllImport("kernel32.dll")] static extern uint ResumeThread(IntPtr thread);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
        const uint Failed = 0xFFFFFFFF;

        // The thread, only when it is the process's: THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION.
        static IntPtr Open(int processId, int threadId) {
            IntPtr thread = OpenThread(0x0002 | 0x0800, false, (uint)threadId);
            if (thread == IntPtr.Zero) throw new InvalidOperationException("the thread can't be opened");
            if (GetProcessIdOfThread(thread) != (uint)processId) {
                CloseHandle(thread);
                throw new InvalidOperationException("the thread isn't that process's");
            }
            return thread;
        }

        // Suspends the thread once for `ms` ms (15 s at most) and resumes it once, whatever happens
        // between: "held <suspend count before> <suspend count at the release>". "no time", with
        // nothing suspended, when that would end after `stopTicks` (UTC).
        public static string Hold(int processId, int threadId, int ms, long stopTicks) {
            if (ms < 0 || ms > 15000) throw new ArgumentOutOfRangeException("ms");
            IntPtr thread = Open(processId, threadId);
            try {
                // Found before the thread is held, so that the release has nothing left to load.
                Marshal.Prelink(typeof(Freeze).GetMethod("ResumeThread", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static));
                if (DateTime.UtcNow.Ticks + ms * TimeSpan.TicksPerMillisecond > stopTicks) return "no time";
                uint before = Failed;
                uint release = Failed;
                try {
                    before = SuspendThread(thread);
                    if (before == Failed) throw new InvalidOperationException("the thread can't be suspended");
                    Thread.Sleep(ms);
                } finally {
                    if (before != Failed) release = ResumeThread(thread);
                }
                return "held " + before + " " + (release == Failed ? "failed" : release.ToString());
            } finally { CloseHandle(thread); }
        }

        // Resumes the thread until it isn't suspended: how many times that took. It suspends nothing,
        // and resuming a thread that runs does nothing.
        public static int Release(int processId, int threadId) {
            IntPtr thread = Open(processId, threadId);
            try {
                for (int n = 0; ; ++n) {
                    uint count = ResumeThread(thread);
                    if (count == Failed) throw new InvalidOperationException("the thread can't be resumed");
                    if (count == 0) return n;
                }
            } finally { CloseHandle(thread); }
        }
    }
}
'@
if (-not ('LilDiagCheck.Freeze' -as [type])) { Add-Type -TypeDefinition $freezeSource }
# A freeze starts only with this long left in the stretch, and its helper is ended after this long.
$freezeLimitMs = 15000
# The helper: a hidden process that holds the thread for `ms` ms by itself. Its console is its own, so
# Ctrl+C here doesn't reach it, and it says how it went only after the release.
function Start-FreezeHelper([int]$processId, [int]$threadId, [int]$ms, [long]$stopTicks) {
    $psi = [System.Diagnostics.ProcessStartInfo]::new((Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'))
    $run = "Add-Type -TypeDefinition @'`n$freezeSource`n'@`n[LilDiagCheck.Freeze]::Hold($processId, $threadId, $ms, $stopTicks)"
    foreach ($a in '-NoProfile', '-NonInteractive', '-Command', $run) { $psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    # PowerShell 7's module folders aren't Windows PowerShell's.
    [void]$psi.Environment.Remove('PSModulePath')
    $helper = [System.Diagnostics.Process]::Start($psi)
    $helper.StandardInput.Close()
    return $helper
}
# Freezes the thread for `ms` ms through the helper, with `watch` run meanwhile. Returns {said, left}:
# the helper's answer, and how many resumes the thread still needed after it, which must be 0.
function Invoke-Freeze([int]$processId, [int]$threadId, [int]$ms, [scriptblock]$watch = {}) {
    $stopAt = if ($null -eq $script:stopAt) { [DateTime]::MaxValue } else { $script:stopAt }
    if ([DateTime]::UtcNow -gt $stopAt.AddMilliseconds(-$freezeLimitMs)) { throw "out of the stretch's time" }
    $out = [pscustomobject]@{ said = 'the helper did not finish'; left = -1 }
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $helper = $null
    try {
        $helper = Start-FreezeHelper $processId $threadId $ms $stopAt.Ticks
        [void](& $watch)
    } finally {
        if ($helper) {
            if ($helper.WaitForExit([Math]::Max(0, $freezeLimitMs - [int]$clock.ElapsedMilliseconds))) {
                $out.said = ($helper.StandardOutput.ReadToEnd() + $helper.StandardError.ReadToEnd()).Trim()
            } else {
                try { $helper.Kill() } catch { }
                [void]$helper.WaitForExit(5000)
            }
            $out.left = [LilDiagCheck.Freeze]::Release($processId, $threadId)
            if ($out.left -ne 0) { Write-Host "the thread was still suspended: resumed $($out.left) time(s)" }
        }
    }
    if ($out.said -eq 'no time') { throw "out of the stretch's time" }
    return $out
}

# --- The disk checks -------------------------------------------------------------------------
function Get-Listing([string]$dir) {
    if (-not (Test-Path -LiteralPath $dir)) { return @() }
    @(Get-ChildItem -LiteralPath $dir -Force -File | Sort-Object Name | ForEach-Object { $_.Name })
}
# The lines of the app's log that name these panels with an error word: a QML error from one of them.
function Get-PanelErrors([string[]]$lines) {
    @($lines | Where-Object { $_ -match 'panels/(diagnostics|backups)' -and $_ -match 'TypeError|ReferenceError|Cannot |is not|Binding loop|Unable to' })
}
# Failures of a diagnostics bundle at `file`: a ZIP that opens, with the entries every bundle has
# and a manifest of a bundle.
function Test-Bundle([string]$file) {
    $out = [System.Collections.Generic.List[string]]::new()
    if (-not (Test-Path -LiteralPath $file)) { $out.Add('no file'); return $out }
    try {
        $zip = [IO.Compression.ZipFile]::OpenRead($file)
        try {
            $names = @($zip.Entries | ForEach-Object { $_.FullName })
            foreach ($n in 'manifest.json', 'versions.json', 'errors.json', 'hardware.json', 'engines.json') {
                if ($names -notcontains $n) { $out.Add("no $n") }
            }
            $entry = $zip.GetEntry('manifest.json')
            if ($entry) {
                $reader = [IO.StreamReader]::new($entry.Open())
                try { $manifest = $reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose() }
                if ($manifest.bundle -ne 1) { $out.Add("the manifest's bundle is $($manifest.bundle)") }
            }
        } finally { $zip.Dispose() }
    } catch { $out.Add('not a valid ZIP') }
    return $out
}
# Whether a shell window's LocationURL is `folder`.
function Test-SameFolder([string]$locationUrl, [string]$folder) {
    if (-not $locationUrl) { return $false }
    try { $local = ([Uri]$locationUrl).LocalPath } catch { return $false }
    return [string]::Equals($local.TrimEnd('\'), $folder.TrimEnd('\'), [StringComparison]::OrdinalIgnoreCase)
}

function Self-Test {
    $d = Join-Path ([IO.Path]::GetTempPath()) ("lil-diagcheck-selftest-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory $d | Out-Null
    try {
        $src = Join-Path $d 'src'
        New-Item -ItemType Directory $src | Out-Null
        foreach ($n in 'versions.json', 'errors.json', 'hardware.json', 'engines.json') { Set-Content -LiteralPath (Join-Path $src $n) -Value '{}' }
        Set-Content -LiteralPath (Join-Path $src 'manifest.json') -Value '{"bundle": 1}'
        $good = Join-Path $d 'good.zip'
        [IO.Compression.ZipFile]::CreateFromDirectory($src, $good)
        $r = @(Test-Bundle $good)
        Check ($r.Count -eq 0) "self-test: a good bundle passes ($($r -join '; '))"
        Remove-Item -LiteralPath (Join-Path $src 'engines.json')
        $partial = Join-Path $d 'partial.zip'
        [IO.Compression.ZipFile]::CreateFromDirectory($src, $partial)
        $r = @(Test-Bundle $partial)
        Check ($r.Count -eq 1 -and $r[0] -eq 'no engines.json') 'self-test: a missing entry fails'
        $text = Join-Path $d 'text.zip'
        Set-Content -LiteralPath $text -Value 'not a zip'
        $r = @(Test-Bundle $text)
        Check ($r.Count -eq 1 -and $r[0] -eq 'not a valid ZIP') 'self-test: a file that is no ZIP fails'
        $r = @(Test-Bundle (Join-Path $d 'missing.zip'))
        Check ($r.Count -eq 1 -and $r[0] -eq 'no file') 'self-test: no file fails'
        $folderUrl = ([Uri]$d).AbsoluteUri
        Check (Test-SameFolder $folderUrl $d) 'self-test: a window on the folder is told by its URL'
        Check (-not (Test-SameFolder $folderUrl (Join-Path $d 'src'))) 'self-test: a window on another folder is not'
        Check (-not (Test-SameFolder '' $d)) 'self-test: a window with no location is not'
        $qml = 'qrc:/qt/qml/Lilith/UiKit/qml/panels'
        $bad = @(Get-PanelErrors @("$qml/diagnostics/FindingDetail.qml:40:5: TypeError: Cannot read property 'width' of null",
            "$qml/backups/BackupsPanel.qml:7:3: QML Text: Binding loop detected for property `"width`"",
            "$qml/hardware/HardwarePanel.qml:7: TypeError: x", 'opened panels/diagnostics'))
        Check ($bad.Count -eq 2) "self-test: the log check finds a QML error of each of these panels, and no other line ($($bad.Count))"
        # The reader, on controls of this process that are never shown.
        Add-Type -AssemblyName System.Windows.Forms
        $box = [System.Windows.Forms.TextBox]::new()
        $combo = [System.Windows.Forms.ComboBox]::new()
        $parent = [System.Windows.Forms.Panel]::new()
        $inner = [System.Windows.Forms.Panel]::new()
        try {
            $box.Text = 'typed'
            $r = Get-NativeText $box.Handle
            Check ($r.ok -and $r.text -ceq 'typed') 'self-test: the reader reads a text box'
            $box.Text = ''
            $r = Get-NativeText $box.Handle
            Check ($r.ok -and $r.text -ceq '') 'self-test: the reader tells an empty box from an unread one'
            $r = Get-NativeText ([System.IntPtr]::Zero)
            Check (-not $r.ok) 'self-test: no window is not read as empty'
            $combo.DropDownStyle = [System.Windows.Forms.ComboBoxStyle]::DropDownList
            [void]$combo.Items.Add('ZIP files (*.zip)')
            $combo.SelectedIndex = 0
            $r = Get-NativeText $combo.Handle
            Check ($r.ok -and $r.text -ceq 'ZIP files (*.zip)') 'self-test: the reader reads a drop-down list''s selection'
            $parent.Controls.Add($inner)
            $inner.Controls.Add($combo)
            [void]$parent.Handle; [void]$inner.Handle; [void]$combo.Handle
            $class = [System.Text.StringBuilder]::new(256)
            [void][LilDiagCheck.Win]::GetClassNameW($combo.Handle, $class, $class.Capacity)
            Check ([LilDiagCheck.Win]::FindUnder($parent.Handle, $class.ToString()) -eq $combo.Handle) 'self-test: a window is found by its class, at any depth under its host'
            Check ([LilDiagCheck.Win]::FindUnder($inner.Handle, 'NoSuchClass') -eq [System.IntPtr]::Zero) 'self-test: no window of the class is zero'
        } finally { $box.Dispose(); $parent.Dispose() }
    } finally { Remove-Item -Recurse -Force -LiteralPath $d }
}

# A hidden cmd.exe that answers on its pipe while its one thread runs: the freeze's self-test. It ends
# when its input closes.
function Start-Victim {
    $psi = [System.Diagnostics.ProcessStartInfo]::new((Join-Path $env:SystemRoot 'System32\cmd.exe'))
    foreach ($a in '/d', '/q', '/k', 'rem') { $psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $v = [pscustomobject]@{ process = $p; thread = 0; asked = 0; line = $null }
    if (-not (Test-Answer $v 10000)) { throw 'the self-test''s cmd.exe doesn''t answer' }
    $v.thread = (@($p.Threads) | Sort-Object StartTime | Select-Object -First 1).Id
    return $v
}
# Whether `v` answers a new question within `ms` ms.
function Test-Answer($v, [int]$ms) {
    $v.asked++
    $v.process.StandardInput.WriteLine("echo answer-$($v.asked)")
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        if (-not $v.line) { $v.line = $v.process.StandardOutput.ReadLineAsync() }
        if (-not $v.line.Wait([Math]::Max(0, $ms - [int]$clock.ElapsedMilliseconds))) { return $false }
        $text = $v.line.Result
        $v.line = $null
        if ($null -eq $text) { return $false }
        if ($text.EndsWith("answer-$($v.asked)")) { return $true }
    }
}
# Until `v` stops answering, 10 s at most: whether it did.
function Wait-Frozen($v) {
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($clock.ElapsedMilliseconds -lt 10000) { if (-not (Test-Answer $v 300)) { return $true } }
    return $false
}
function Self-TestFreeze {
    $d = Join-Path ([IO.Path]::GetTempPath()) ("lil-diagcheck-freeze-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory $d | Out-Null
    $v = $null
    $watcher = $null
    try {
        $v = Start-Victim
        $id = $v.process.Id
        # Nothing is suspended for another process's thread, or without the time for the whole freeze.
        $why = ''
        try { [void][LilDiagCheck.Freeze]::Hold($PID, $v.thread, 100, [DateTime]::MaxValue.Ticks) } catch { $why = "$_" }
        Check ($why -like "*isn't that process's*") 'self-test: a thread of another process is refused'
        $said = [LilDiagCheck.Freeze]::Hold($id, $v.thread, 3000, [DateTime]::UtcNow.AddSeconds(2).Ticks)
        Check ($said -eq 'no time' -and (Test-Answer $v 1000)) "self-test: a freeze that would end past the deadline doesn't start ($said)"
        $script:stopAt = [DateTime]::UtcNow.AddMilliseconds($freezeLimitMs - 1000)
        $why = ''
        try { [void](Invoke-Freeze $id $v.thread 1000) } catch { $why = "$_" } finally { $script:stopAt = $null }
        Check ($why -like "out of the stretch's time*" -and (Test-Answer $v 1000)) "self-test: with under $($freezeLimitMs / 1000) s left the helper isn't started"

        # A normal release.
        $seen = [pscustomobject]@{ frozen = $false }
        $r = Invoke-Freeze $id $v.thread 3000 { $seen.frozen = Wait-Frozen $v }
        Check ($seen.frozen) 'self-test: normal release: the process doesn''t answer while its thread is held'
        Check ($r.said -eq 'held 0 1' -and $r.left -eq 0) "self-test: normal release: suspended once, resumed once, nothing left to resume ($($r.said), $($r.left) left)"
        Check (Test-Answer $v 5000) 'self-test: normal release: it answers again'

        # The watching part throws.
        $seen.frozen = $false
        $why = ''
        try { [void](Invoke-Freeze $id $v.thread 3000 { $seen.frozen = Wait-Frozen $v; throw 'the watching part failed' }) } catch { $why = "$_" }
        Check ($seen.frozen -and $why -eq 'the watching part failed') 'self-test: a failure while the thread is held reaches the caller'
        $answers = Test-Answer $v 1000
        $left = [LilDiagCheck.Freeze]::Release($id, $v.thread)
        Check ($answers -and $left -eq 0) "self-test: after that failure it answers again, with nothing left to resume ($left)"

        # The helper is ended while it holds the thread: this script releases it.
        $r = Invoke-Freeze $id $v.thread 5000 { if (Wait-Frozen $v) { $helper.Kill() } }
        Check ($r.left -eq 1 -and (Test-Answer $v 1000)) "self-test: with the helper ended meanwhile, the script resumes the thread itself ($($r.left) time)"

        # The watching process is killed: another PowerShell with this script's own functions.
        $file = Join-Path $d 'watcher.ps1'
        Set-Content -LiteralPath $file -Encoding utf8 -Value @(
            '$ErrorActionPreference = ''Stop''', '$script:stopAt = $null', "`$freezeLimitMs = $freezeLimitMs",
            "`$freezeSource = @'", $freezeSource, "'@", 'Add-Type -TypeDefinition $freezeSource',
            "function Start-FreezeHelper {${function:Start-FreezeHelper}}", "function Invoke-Freeze {${function:Invoke-Freeze}}",
            "Invoke-Freeze $id $($v.thread) 5000 { Start-Sleep 60 }")
        $psi = [System.Diagnostics.ProcessStartInfo]::new([Environment]::ProcessPath)
        foreach ($a in '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $file) { $psi.ArgumentList.Add($a) }
        $psi.UseShellExecute = $false
        $psi.CreateNoWindow = $true
        $watcher = [System.Diagnostics.Process]::Start($psi)
        $frozen = Wait-Frozen $v
        $running = -not $watcher.HasExited
        $watcher.Kill()
        $dead = $watcher.WaitForExit(5000)
        $still = -not (Test-Answer $v 300)
        Check ($frozen -and $running -and $dead -and $still) 'self-test: the watching process is killed while the thread is held, and it stays held'
        $answers = Test-Answer $v 10000
        $left = [LilDiagCheck.Freeze]::Release($id, $v.thread)
        Check ($answers -and $left -eq 0) "self-test: it is released all the same, with nothing left to resume ($left)"
    } finally {
        if ($watcher -and -not $watcher.HasExited) { $watcher.Kill() }
        if ($v) {
            try { $v.process.StandardInput.Close() } catch { }
            if (-not $v.process.WaitForExit(3000)) { $v.process.Kill() }
        }
        Remove-Item -Recurse -Force -LiteralPath $d
    }
}

# --- What (d), (e) and (f) rely on ------------------------------------------------------------------
# The test channel's activation scheme (Env::activation_scheme) and a finding's id that no finding has.
$channel = 'test-diagcheck'
$link = "lil-${channel}:diagnostics/F-000000"
# The core's status line with no backup drive (backup/status.rs), which (d) counts.
$noBackupsLine = 'No backups yet: your work exists only on this disk'
# DiagnosticsText.js's findingGoneLine.
$goneLine = 'The finding you opened is no longer kept.'
# The title of ui.frozen: the first sentence of its explanation page.
$frozenTitle = "A LILITH app's window didn't respond for more than 5 seconds."
# The stall watcher reports once the GUI thread is stuck for over kFrozenMs, 5 s.
$freezeMs = 7000
function Self-TestSource {
    $read = { param($path) Get-Content -Raw -LiteralPath (Join-Path $Repo $path) }
    $m = [regex]::Match((& $read 'crates/lil-platform/src/env.rs'), 'fn scheme_to_parse[\s\S]*?Channel::Test\(id\)[\s\S]*?format!\("([a-z-]+)\{id\}"\)')
    $scheme = $m.Groups[1].Value + ($channel -replace '^test-', '')
    Check ($m.Success -and $link.StartsWith("${scheme}:", [StringComparison]::Ordinal)) "self-test: (e)'s link has the test channel's scheme in the source ($scheme)"
    Check ((& $read 'crates/lil-core/src/backup/status.rs').Contains("`"$noBackupsLine`".to_string()")) 'self-test: (d)''s line is the core''s in the source'
    Check ((& $read 'apps/lil-ui-kit/qml/panels/diagnostics/DiagnosticsText.js').Contains("const findingGoneLine = `"$goneLine`"")) 'self-test: (e)''s line is findingGoneLine in the source'
    $m = [regex]::Match((& $read 'crates/lil-protocol/src/explanations.toml'), '\["ui\.frozen"\]\s*happened = "([^"]*?[.!?])(\s|")')
    Check ($m.Success -and $m.Groups[1].Value -ceq $frozenTitle) 'self-test: (f)''s title is ui.frozen''s in the source'
    $m = [regex]::Match((& $read 'apps/lil-qt-shim/include/lilshim/StallWatchdog.h'), 'kFrozenMs = ([\d'']+);')
    $needs = [int]($m.Groups[1].Value -replace '''', '')
    Check ($m.Success -and $freezeMs -ge $needs + 1000 -and $freezeMs -lt $freezeLimitMs) "self-test: (f)'s $freezeMs ms are at least 1 s more than the stall watcher needs ($needs ms)"
}

# --- The test channel ------------------------------------------------------------------------
$root = Join-Path ([IO.Path]::GetTempPath()) ("lil-diagcheck-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
$outDir = Join-Path $root 'out'
$coreBundles = Join-Path $root "local\LILITH-$channel\diagnostics"
# The PIDs that `lil --no-start status` named on the test channel since this run found it free.
$corePids = [System.Collections.Generic.HashSet[int]]::new()
# A core was on the test channel when this run came: not this run's, so nothing here stops it.
$script:channelTaken = $false
# The core on the test channel, recorded, or 0 for none. The channel in the answer must be the test
# channel's, whatever the environment says.
function Get-CorePid {
    $r = Invoke-LilTimed @('--no-start', 'status')
    if ($r.ExitCode -ne 0) { return 0 }
    $m = [regex]::Match(($r.Output -join "`n"), 'pid (\d+), channel (\S+?)\)')
    if (-not $m.Success -or $m.Groups[2].Value -cne $channel) { return 0 }
    $id = [int]$m.Groups[1].Value
    [void]$corePids.Add($id)
    return $id
}
# The recorded process `id`, if it is still a core run from this deploy folder (a PID can be reused).
function Get-RecordedCore([int]$id) {
    $p = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($p -and $p.Path -and [string]::Equals($p.Path, $coreExe, [StringComparison]::OrdinalIgnoreCase)) { return $p }
    return $null
}
function Enter-TestChannel {
    $env:LIL_CHANNEL = $channel
    $env:LIL_TEST_ROOT = $root
    New-Item -ItemType Directory $root | Out-Null
    foreach ($s in 'roaming', 'local', 'profile', 'out') { New-Item -ItemType Directory (Join-Path $root $s) | Out-Null }
    # The pipe's name comes from the channel alone, so a core left by a crashed run would serve this
    # run from its old root. The channel's name is fixed, so this matters here: the pipes are listed,
    # not asked, as another deploy's core makes `lil --no-start status` fail as if there were none,
    # and cleanup's `lil core stop` could then drain it.
    if ((Get-ChannelPipes $channel).Count -gt 0) {
        $script:channelTaken = $true
        throw "a core or an app already serves $channel, from this deploy or another. It isn't this run's, so nothing was started and it wasn't stopped: end it, then run this again"
    }
    # The core finds no workspace from this folder.
    Set-Location -LiteralPath $root
}
function Invoke-Lil([string[]]$a) {
    $r = Invoke-LilTimed $a
    if ($r.ExitCode -ne 0) { throw "lil $($a -join ' ') exited $($r.ExitCode): $($r.Output -join ' ')" }
    return ($r.Output -join "`n")
}
# Each step's failure counts in the exit code. Unless this is the test channel it does nothing: a
# setup that failed early must not run `lil core stop` against another channel's core.
function Exit-TestChannel {
    if ($env:LIL_CHANNEL -ne $channel) { return }
    if ($script:channelTaken) {
        Write-Host 'the core on the test channel is not this run''s: it stays, with the channel''s registry keys'
    } else {
        try { [void](Get-CorePid) } catch { }
        try { [void](Invoke-LilTimed @('core', 'stop', '--timeout-secs', '20')) } catch { }
        foreach ($id in $corePids) {
            $p = Get-RecordedCore $id
            if ($p -and -not $p.WaitForExit(10000)) {
                Write-Host "stopping the test core, pid $id"
                Stop-Process -Id $id -Force -ErrorAction SilentlyContinue
                [void]$p.WaitForExit(5000)
            }
        }
        $alive = @($corePids | Where-Object { Get-RecordedCore $_ })
        Check ($alive.Count -eq 0) "cleanup: none of the $($corePids.Count) core PID(s) from lil status on the test channel still runs"
    }
    try { Set-Location -LiteralPath $Repo } catch { }
    Remove-Item Env:LIL_CHANNEL, Env:LIL_TEST_ROOT -ErrorAction SilentlyContinue
    $keysLeft = 0
    # Each exactly the test channel's: its registry root, its scheme, and Windows' notification
    # settings entry, which a toast would make.
    $capitalised = $channel.Substring(0, 1).ToUpperInvariant() + $channel.Substring(1)
    $keys = if ($script:channelTaken) { @() } else {
        "HKCU:\Software\LILITH-$channel", "HKCU:\Software\Classes\lil-$channel",
        "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\LILITH.Suite.$capitalised"
    }
    foreach ($k in $keys) {
        if (Test-Path $k) {
            Write-Host "removing the test channel's $k"
            try { Remove-Item -Recurse -Force $k } catch { Write-Host "couldn't remove it: $_" }
        }
        if (Test-Path $k) { ++$keysLeft }
    }
    Check ($keysLeft -eq 0) "cleanup: none of the test channel's $($keys.Count) registry keys is left ($keysLeft)"
    for ($i = 0; $i -lt 20 -and (Test-Path -LiteralPath $root); ++$i) {
        try { Remove-Item -Recurse -Force -LiteralPath $root } catch { Start-Sleep -Milliseconds 500 }
    }
    Check (-not (Test-Path -LiteralPath $root)) 'cleanup: the temporary root is gone'
    # The organisation name is the channel's (apps/lil-image/main.cpp), so Qt's qmlcache goes to the
    # real local data folder, outside the test root. Exactly this channel's folder: on any other
    # channel this function has returned above. A core this run didn't start can be using it.
    if (-not $script:channelTaken) {
        if (-not $env:LOCALAPPDATA) {
            Fail 'cleanup: LOCALAPPDATA is not set, so the test channel''s Qt cache folder could not be looked for'
        } else {
            $cache = Join-Path $env:LOCALAPPDATA "LILITH-$channel"
            for ($i = 0; $i -lt 20 -and (Test-Path -LiteralPath $cache); ++$i) {
                try { Remove-Item -Recurse -Force -LiteralPath $cache } catch { Start-Sleep -Milliseconds 500 }
            }
            Check (-not (Test-Path -LiteralPath $cache)) "cleanup: the test channel's Qt cache folder is gone"
        }
    }
    # A core that hung before any status answered was never recorded: its pipe is the last trace.
    if (-not $script:channelTaken) { Assert-PipeFree $channel }
}

if ($DryRun) {
    Self-Test
    Self-TestSource
    try { Self-TestFreeze } catch { Fail "self-test of the freeze: $_" }
    # Past the stretch's deadline, the input guard (Assert-InputGoesToApp) and the waits stop at once.
    $script:stopAt = [DateTime]::UtcNow.AddSeconds(-1)
    $late = $false
    try { Assert-InStretch } catch { $late = "$_" -like "out of the stretch's time*" }
    $script:stopAt = $null
    Check $late 'self-test: past the stretch''s deadline the check stops'
    try {
        Enter-TestChannel
        $b = (Invoke-Lil @('call', 'diagnostics.bundle', '{}')) | ConvertFrom-Json
        $path = $b.structured.path
        $r = @(Test-Bundle $path)
        Check ($r.Count -eq 0) "dry run: the test core's bundle passes the disk check ($($r -join '; '))"
        Check ((Split-Path -Parent $path) -eq $coreBundles) 'dry run: the bundle is in the folder the cancel check watches'
        $id = Get-CorePid
        Check ($id -ne 0) 'dry run: lil --no-start status names a core on the test channel'
        Check ($null -ne (Get-RecordedCore $id)) 'dry run: that PID runs from this deploy folder'
        Check (Test-Path -LiteralPath $image) 'dry run: lil-image.exe is deployed'
        Check (Test-Path -LiteralPath (Join-Path $Deploy 'qml\QtQuick\Dialogs')) 'dry run: QtQuick\Dialogs is deployed'
        Check (Test-Path -LiteralPath (Join-Path $Repo 'tools\sandbox\hands-off.ps1')) 'dry run: the hands-off pop-up is there'
        Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
        Pass 'dry run: UI Automation loads'
        $count = (New-Object -ComObject Shell.Application).Windows().Count
        Check ($count -is [int]) 'dry run: the shell window list can be read'
    } catch { Fail "dry run: $_" } finally {
        try { Exit-TestChannel } catch { Fail "cleanup: $_" }
    }
    Write-Summary
    exit ([int]($failures.Count -gt 0))
}

# --- 1. The pop-up -------------------------------------------------------------------------------
$state = Join-Path ([IO.Path]::GetTempPath()) ("lil-diagcheck-{0}.state" -f $PID)
$capSec = 600
$psi = [System.Diagnostics.ProcessStartInfo]::new((Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'))
foreach ($a in '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $Repo 'tools\sandbox\hands-off.ps1'),
               '-What', "checks Diagnostics (a window, a save dialog and an Explorer window open; the window freezes for $($freezeMs / 1000) s)", '-WarnSec', '10', '-RunSec', '120',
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

# --- 2. The check --------------------------------------------------------------------------------
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
function Prop($p, $v) { [System.Windows.Automation.PropertyCondition]::new($p, $v) }
function And($a, $b) { [System.Windows.Automation.AndCondition]::new($a, $b) }
function Wait-For([scriptblock]$find, [int]$sec, [string]$what) {
    $end = (Get-Date).AddSeconds($sec)
    while ((Get-Date) -lt $end) {
        Assert-InStretch
        $e = & $find
        if ($e) { return $e }
        Start-Sleep -Milliseconds 250
    }
    throw "timed out after $sec s waiting for $what"
}
function Find-Window([int]$procId, [string]$name) {
    $c = Prop $AE::ProcessIdProperty $procId
    if ($name) { $c = And $c (Prop $AE::NameProperty $name) }
    $c = And $c (Prop $AE::ControlTypeProperty ([System.Windows.Automation.ControlType]::Window))
    $e = Retry-Walk { $AE::RootElement.FindFirst($TS::Children, $c) }
    if (-not $e -and $script:main) { $e = Retry-Walk { $script:main.FindFirst($TS::Descendants, $c) } }
    return $e
}
function Get-WindowProcess([System.IntPtr]$hwnd) {
    $owner = [uint32]0
    [void][LilDiagCheck.Win]::GetWindowThreadProcessId($hwnd, [ref]$owner)
    return [int]$owner
}
# Throws unless the foreground window, and the window under the target's point, are lil-image's: no
# key or press goes to whatever else is in front. The target is `$e`, or the middle of its window
# `$win` when `$e` has no point inside that window (scrolled away). Another program's window is
# never named.
function Assert-InputGoesToApp($e, $win, [string]$what) {
    $end = (Get-Date).AddSeconds(3)
    while ($true) {
        Assert-InStretch
        $front = [LilDiagCheck.Win]::GetForegroundWindow()
        $frontOk = $front -ne [System.IntPtr]::Zero -and (Get-WindowProcess $front) -eq $script:app.Id
        $area = $win.Current.BoundingRectangle
        $r = $e.Current.BoundingRectangle
        $x = $r.X + $r.Width / 2
        $y = $r.Y + $r.Height / 2
        if ($r.IsEmpty -or $x -lt $area.Left -or $x -ge $area.Right -or $y -lt $area.Top -or $y -ge $area.Bottom) {
            $x = $area.X + $area.Width / 2
            $y = $area.Y + $area.Height / 2
        }
        $point = [LilDiagCheck.Win+POINT]::new()
        $point.X = [int]$x
        $point.Y = [int]$y
        $under = [LilDiagCheck.Win]::WindowFromPoint($point)
        $underOk = $under -ne [System.IntPtr]::Zero -and (Get-WindowProcess $under) -eq $script:app.Id
        if ($frontOk -and $underOk) { return }
        if ((Get-Date) -gt $end) {
            throw "no input was sent ($what): $(if (-not $frontOk) { "the foreground window isn't lil-image's" } else { "the window under the target isn't lil-image's" })"
        }
        Start-Sleep -Milliseconds 200
    }
}
# Keys, once that holds.
function Send-Keys([string]$keys, $e, $win, [string]$what) {
    Assert-InputGoesToApp $e $win $what
    [System.Windows.Forms.SendKeys]::SendWait($keys)
}
# A press of a control of the app's main window or a floating dock, once that holds: its Invoke
# pattern, else Space with the focus on it.
function Invoke-Element($e, [string]$what) {
    Show-App
    Assert-InputGoesToApp $e $script:main $what
    $p = $null
    if ($e.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke(); return }
    Assert-InStretch
    try { $e.SetFocus() } catch { }
    Send-Keys ' ' $e $script:main $what
}
# `e`'s window in front, through Win32 (UIA's SetFocus is refused on a top-level window). Windows keeps
# the front from a program for a few minutes after the person's last input, and no input may be sent
# to get round that: keep asking, up to 240 s, then fail. Another program is never named.
function Show-Element($e) {
    $end = (Get-Date).AddSeconds(240)
    $waited = $false
    while ($true) {
        Assert-InStretch
        try { [void][LilDiagCheck.Win]::SetForegroundWindow([System.IntPtr]$e.Current.NativeWindowHandle) } catch { }
        Start-Sleep -Milliseconds 300
        if ((Get-WindowProcess ([LilDiagCheck.Win]::GetForegroundWindow())) -eq $script:app.Id) { return }
        if ((Get-Date) -gt $end) { throw "lil-image's window didn't get the front in 240 s" }
        if (-not $waited) {
            $waited = $true
            Write-Host 'Windows keeps the front for now: waiting for it to let go (up to 240 s). Stay off the mouse and keyboard.'
        }
        Start-Sleep -Seconds 1
    }
}
function Show-App { Show-Element $script:main }
# The app's top-level windows (the main window, a floating dock, a dialog).
function App-Windows {
    @(Retry-Walk { $AE::RootElement.FindAll($TS::Children, (Prop $AE::ProcessIdProperty $script:app.Id)) })
}
# The main window, found afresh: an element found early can stay empty (UI Automation kept an early
# view). The shell's is titled "LILITH" (or "LILITH — <project>"); else the first one.
function Find-Main {
    $wins = App-Windows
    $found = $wins | Where-Object { $_.Current.Name -like 'LILITH*' } | Select-Object -First 1
    if ($found) { return $found }
    if ($wins.Count -gt 0) { return $wins[0] }
    return $null
}
# The first element named `name`, under `in` or else under any window of the app.
function Find-Named($in, [string]$name) {
    $c = Prop $AE::NameProperty $name
    $e = Retry-Walk { $in.FindFirst($TS::Descendants, $c) }
    if ($e) { return $e }
    foreach ($w in App-Windows) { $e = Retry-Walk { $w.FindFirst($TS::Descendants, $c) }; if ($e) { return $e } }
    return $null
}
# How many elements of the app's windows are named `name`.
function Count-Named([string]$name) {
    $n = 0
    foreach ($w in App-Windows) { $n += (Retry-Walk { $w.FindAll($TS::Descendants, (Prop $AE::NameProperty $name)) }).Count }
    return $n
}
# The first element whose name starts with `prefix`, under any window of the app.
function Find-NameStarting([string]$prefix) {
    foreach ($root2 in App-Windows) {
        $all = Retry-Walk { $root2.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) }
        foreach ($e in $all) { try { if ($e.Current.Name.StartsWith($prefix)) { return $e } } catch { } }
    }
    return $null
}
# A panel's own element, there only while the panel is in front of its tabs: Qt leaves invisible items
# out of the UIA tree.
function Find-Panel([string]$title) {
    $c = And (Prop $AE::NameProperty $title) (Prop $AE::ControlTypeProperty ([System.Windows.Automation.ControlType]::Pane))
    foreach ($w in App-Windows) { $e = Retry-Walk { $w.FindFirst($TS::Descendants, $c) }; if ($e) { return $e } }
    return $null
}
# The panel `title` in front: its dock tab through UIA (select, else invoke), else its shortcut `keys`;
# then `found` must find `what`. Returns how.
function Open-Panel([string]$title, [string]$keys, [string]$shortcut, [scriptblock]$found, [string]$what) {
    $how = ''
    $tabName = And (Prop $AE::NameProperty $title) (Prop $AE::ControlTypeProperty ([System.Windows.Automation.ControlType]::TabItem))
    $tab = $null
    try {
        $tab = Wait-For {
            $script:main = Find-Main
            if ($script:main) { Retry-Walk { $script:main.FindFirst($TS::Descendants, $tabName) } }
        } 20 "the $title tab"
    } catch { Rethrow-Stretch $_ }
    if ($tab) {
        Assert-InStretch
        $p = $null
        if ($tab.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { $p.Select(); $how = 'its dock tab (select)' }
        elseif ($tab.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke(); $how = 'its dock tab (invoke)' }
    }
    if (-not $how) { Show-App; Send-Keys $keys $script:main $script:main $shortcut; $how = $shortcut }
    try {
        [void](Wait-For $found 15 $what)
    } catch {
        Rethrow-Stretch $_
        if ($how -eq $shortcut) { throw }
        Show-App; Send-Keys $keys $script:main $script:main $shortcut; $how = "$shortcut (after $how did nothing)"
        [void](Wait-For $found 15 $what)
    }
    return $how
}
# Diagnostics in front, and what it reads only once it is shown must be there: its keep-awake line, from
# `desktop.get`.
function Open-DiagnosticsPanel {
    $how = Open-Panel 'Diagnostics' '^6' 'Ctrl+6' {
        $e = Find-NameStarting 'Keep-awake is '
        if ($e) { $e } else { Find-NameStarting "This PC doesn't let LILITH" }
    } 'the keep-awake line'
    Pass "$how opened Diagnostics: its keep-awake line, read from desktop.get, shows"
}

# On a failure: every window of the app as UIA shows it (depth, control type, name, automation
# id, offscreen, enabled), into <DiagDir>\uia-tree.txt, at most 4000 elements.
function Save-UiaTree([string]$path) {
    $lines = [System.Collections.Generic.List[string]]::new()
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $walk = {
        param($e, [int]$depth)
        if ($lines.Count -ge 4000) { return }
        try {
            $c = $e.Current
            # Names only for the app's own Qt elements (their ids start "QGuiApplication"):
            # nothing of the system dialogs, whose lists show the PC's own folders and files.
            $ours = $c.AutomationId.StartsWith('QGuiApplication') -or ($depth -eq 0 -and $c.Name -like 'LILITH*')
            # The panel's own banner can name the temporary folder, which names the account: masked before the cut.
            $shown = Hide-Paths $c.Name
            $name = if (-not $ours) { '' } elseif ($shown.Length -gt 100) { $shown.Substring(0, 100) + '…' } else { $shown }
            $lines.Add(('{0}{1} "{2}" id={3} offscreen={4} enabled={5}' -f ('  ' * $depth), $c.ControlType.ProgrammaticName, $name, $c.AutomationId, $c.IsOffscreen, $c.IsEnabled))
            # The save dialog's file list, navigation pane and address bar or breadcrumb: the
            # node alone, nothing under it.
            if ($c.AutomationId -in 'listview', 'ProperTreeHost', '40965', '41477' -or $c.ClassName -in 'Breadcrumb Parent', 'Address Band Root') { return }
        } catch { $lines.Add(('{0}(gone)' -f ('  ' * $depth))); return }
        $child = $walker.GetFirstChild($e)
        while ($child) { & $walk $child ($depth + 1); $child = $walker.GetNextSibling($child) }
    }
    foreach ($w in App-Windows) { & $walk $w 0 }
    Set-Content -LiteralPath $path -Value $lines -Encoding utf8
}

$dialogTitle = 'Save the diagnostics bundle'
# An enabled element of the app named `name`, waited for up to `sec` seconds.
function Wait-Enabled([string]$name, [int]$sec, [string]$what) {
    return Wait-For { $b = Find-Named $script:main $name; if ($b -and $b.Current.IsEnabled) { $b } } $sec $what
}
# The save dialog (QA-121): from the panel, "Export diagnostics bundle" opens the preview and its
# "Save…" the save step; in the save step already (after a cancel), "Choose a file…" alone.
function Open-SaveDialog {
    $choose = Find-Named $script:main 'Choose a file…'
    if (-not ($choose -and $choose.Current.IsEnabled)) {
        $btn = Wait-Enabled 'Export diagnostics bundle' 30 'an enabled export button'
        Invoke-Element $btn 'the export button'
        $save = Wait-Enabled 'Save…' 30 'the preview''s "Save…"'
        Invoke-Element $save 'the preview''s "Save…"'
        $choose = Wait-Enabled 'Choose a file…' 15 'the save step''s "Choose a file…"'
    }
    Invoke-Element $choose 'the save step''s "Choose a file…"'
    return Wait-For { Find-Window $script:app.Id $dialogTitle } 20 'the save dialog'
}
# SendKeys' own characters, escaped.
function Escape-Keys([string]$s) { [regex]::Replace($s, '[+^%~(){}\[\]]', '{$0}') }
# A child of the dialog with automation id `id`, any control type, invoked; false when it has
# no Invoke pattern.
function Invoke-DialogId($dlg, [string]$id) {
    $e = $dlg.FindFirst($TS::Children, (Prop $AE::AutomationIdProperty $id))
    if (-not $e) { $e = $dlg.FindFirst($TS::Descendants, (Prop $AE::AutomationIdProperty $id)) }
    $p = $null
    if ($e -and $e.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) {
        Show-Element $dlg
        Assert-InputGoesToApp $e $dlg "the dialog's button $id"
        $p.Invoke()
        return $true
    }
    return $false
}
# The dialog's file name box: id 1001 under FileNameControlHost, any control type.
function Get-NameBox($dlg) {
    $hostPane = Wait-For { $dlg.FindFirst($TS::Descendants, (Prop $AE::AutomationIdProperty 'FileNameControlHost')) } 10 'the file name box''s host'
    $box = $hostPane.FindFirst($TS::Descendants, (Prop $AE::AutomationIdProperty '1001'))
    if ($box) { return $box }
    return $hostPane
}
# The dialog's control with automation id `id` under its host `hostId`, any control type, and never
# one found outside that host: the address bar has an id 1001 too. {hostPane, control}; either can
# be $null.
function Find-HostedControl($dlg, [string]$hostId, [string]$id) {
    $hostPane = $null
    try { $hostPane = Wait-For { $dlg.FindFirst($TS::Descendants, (Prop $AE::AutomationIdProperty $hostId)) } 10 "the host $hostId" } catch { Rethrow-Stretch $_ }
    $control = if ($hostPane) { $hostPane.FindFirst($TS::Descendants, (Prop $AE::AutomationIdProperty $id)) } else { $null }
    return [pscustomobject]@{ hostPane = $hostPane; control = $control }
}
# What a hosted control holds: {found, read, text, how}. UI Automation's patterns where it has them
# (these controls can show as Panes, with none), else its window. `readEditUnderHost`: an Edit in the
# host's windows stands in for a control with no window of its own. Only this control is read: never
# the dialog's file list, navigation pane, address bar or breadcrumb.
function Read-HostedControl($dlg, [string]$hostId, [string]$id, [bool]$readEditUnderHost) {
    $found = Find-HostedControl $dlg $hostId $id
    $out = [pscustomobject]@{ found = [bool]$found.control; read = $false; text = ''; how = '' }
    if (-not $found.control) { return $out }
    $c = $found.control
    $p = $null
    try {
        if ($c.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$p)) {
            $out.read = $true; $out.text = [string]$p.Current.Value; $out.how = 'its value pattern'
            return $out
        }
        $p = $null
        if ($c.TryGetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern, [ref]$p)) {
            $selected = @($p.Current.GetSelection())
            if ($selected.Count -gt 0) {
                $out.read = $true; $out.text = [string]$selected[0].Current.Name; $out.how = 'its selection pattern'
                return $out
            }
        }
        $p = $null
        if ($c.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$p)) {
            $out.read = $true; $out.text = [string]$p.DocumentRange.GetText(4096); $out.how = 'its text pattern'
            return $out
        }
        $native = Get-NativeText ([System.IntPtr]$c.Current.NativeWindowHandle)
        if ($native.ok) {
            $out.read = $true; $out.text = $native.text; $out.how = 'its window'
            return $out
        }
        if ($readEditUnderHost) {
            $hostWindow = [System.IntPtr]$found.hostPane.Current.NativeWindowHandle
            if ($hostWindow -ne [System.IntPtr]::Zero) {
                $native = Get-NativeText ([LilDiagCheck.Win]::FindUnder($hostWindow, 'Edit'))
                if ($native.ok) {
                    $out.read = $true; $out.text = $native.text; $out.how = 'the Edit under its host'
                    return $out
                }
            }
        }
    } catch { Write-Host 'a dialog control went away while it was read' }
    return $out
}
# The text the file type box shows: the ComboBox window under FileTypeControlHost's window, and no
# window outside that host. '' when there is none to read. It sends no input.
function Read-FileTypeBox($dlg) {
    try {
        $hostPane = Wait-For { $dlg.FindFirst($TS::Descendants, (Prop $AE::AutomationIdProperty 'FileTypeControlHost')) } 10 'the file type box''s host'
        $hostWindow = [System.IntPtr]$hostPane.Current.NativeWindowHandle
        if ($hostWindow -eq [System.IntPtr]::Zero) { return '' }
        $native = Get-NativeText ([LilDiagCheck.Win]::FindUnder($hostWindow, 'ComboBox'))
        if ($native.ok) { return $native.text }
    } catch { Rethrow-Stretch $_; Write-Host 'the file type box''s host went away or was not there' }
    return ''
}
# A dialog control's shape for the fix: control types, ids, classes, whether it has a window, and its
# patterns, to depth 3. No name and no value: this is safe to keep whatever the control holds.
function Get-ControlShape($dlg, [string]$hostId) {
    $lines = [System.Collections.Generic.List[string]]::new()
    $hostPane = $dlg.FindFirst($TS::Descendants, (Prop $AE::AutomationIdProperty $hostId))
    if (-not $hostPane) { $lines.Add("no element with id $hostId"); return $lines }
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $walk = {
        param($e, [int]$depth)
        if ($lines.Count -ge 40) { return }
        try {
            $c = $e.Current
            $patterns = @($e.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName -replace 'PatternIdentifiers\.Pattern$', '' }) -join ','
            $lines.Add(('{0}{1} id={2} class={3} window={4} patterns={5}' -f ('  ' * $depth), $c.ControlType.ProgrammaticName, $c.AutomationId, $c.ClassName, ($c.NativeWindowHandle -ne 0), $patterns))
        } catch { $lines.Add(('{0}(gone)' -f ('  ' * $depth))); return }
        if ($depth -ge 3) { return }
        $child = $walker.GetFirstChild($e)
        while ($child) { & $walk $child ($depth + 1); $child = $walker.GetNextSibling($child) }
    }
    & $walk $hostPane 0
    return $lines
}
# A box of the dialog couldn't be read: the shape in the output and, with the app's tree, in -DiagDir.
function Save-DialogShape($dlg, [string]$hostId) {
    $shape = @(Get-ControlShape $dlg $hostId)
    $shape | ForEach-Object { Write-Host "  $_" }
    try {
        New-Item -ItemType Directory -Force $DiagDir | Out-Null
        Add-Content -LiteralPath (Join-Path $DiagDir 'dialog-shape.txt') -Value (@("--- $hostId") + $shape) -Encoding utf8
        Save-UiaTree (Join-Path $DiagDir 'uia-tree.txt')
    } catch { Write-Host "the diagnostics weren't saved: $_" }
}
# The full path into the file name box (the dialog goes to its folder), then Save (id 1, else Enter).
function Save-As($dlg, [string]$path) {
    $box = Get-NameBox $dlg
    $vp = $null
    $typed = $false
    if ($box.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$vp)) {
        Show-Element $dlg
        Assert-InputGoesToApp $box $dlg 'the file name box'
        try { $vp.SetValue($path); $typed = $true; Write-Host 'file name: set through its value pattern' } catch { }
    }
    if (-not $typed) {
        # The file name box has the keyboard focus when the dialog opens.
        Show-Element $dlg
        try { $box.SetFocus() } catch { }
        Send-Keys '^a' $box $dlg 'the file name box'
        # Each character after its own check: a window taking the focus gets none of the rest.
        foreach ($key in [regex]::Matches((Escape-Keys $path), '\{.\}|.')) { Send-Keys $key.Value $box $dlg 'the file name box' }
        Write-Host 'file name: typed'
        Start-Sleep -Milliseconds 300
        Send-Keys '{ENTER}' $box $dlg 'the file name box'
        return
    }
    if (-not (Invoke-DialogId $dlg '1')) {
        Show-Element $dlg; try { $box.SetFocus() } catch { }
        Send-Keys '{ENTER}' $box $dlg 'the file name box'
    }
}
# Cancel: id 2, else Escape.
function Cancel-Dialog($dlg) {
    if (-not (Invoke-DialogId $dlg '2')) { Show-Element $dlg; Send-Keys '{ESC}' $dlg $dlg 'the dialog' }
}
# The shell's Explorer window on `folder`, or $null. Only the location of each window is read:
# no other window is named, logged or touched.
function Find-ExplorerWindow([string]$folder) {
    $shell = New-Object -ComObject Shell.Application
    foreach ($w in @($shell.Windows())) {
        try { if (Test-SameFolder $w.LocationURL $folder) { return $w } } catch { }
    }
    return $null
}

# How many lines of the app's log say that Windows refused it the front (lilshim::activate).
function Count-FrontRefused {
    $log = Get-ChildItem -LiteralPath (Join-Path $root "local\LILITH-$channel\logs") -Filter 'lil-image.*.log' -ErrorAction SilentlyContinue
    if (-not $log) { return 0 }
    return @($log | Get-Content | Where-Object { $_ -match 'SetForegroundWindow was refused' }).Count
}

$script:app = $null
$script:main = $null
$script:second = $null
try {
    Enter-TestChannel
    Assert-InStretch
    $script:app = Start-Process -FilePath $image -WorkingDirectory $root -PassThru
    # Held open, so its exit code can be read after it has ended.
    [void]$script:app.Handle
    [void](Wait-For { Find-Window $script:app.Id '' } 40 'the lil-image window')
    [void](Wait-For { if ((Get-CorePid) -ne 0) { $true } } 30 'a core on the test channel')
    $script:main = Wait-For { Find-Main } 10 'the main window'
    Pass 'the lil-image started on the test channel has a window'
    Open-DiagnosticsPanel
    $file = Join-Path $outDir 'bundle.zip'

    # (a) The dialog, then Cancel.
    $dlg = Open-SaveDialog
    Pass '(a) "Export diagnostics bundle", "Save…" and "Choose a file…" opened a window with the dialog''s title'
    # The filter: only the app's own text can be there, and it is printed only when it is that.
    $filter = Read-FileTypeBox $dlg
    if ($filter -eq '') {
        Not-Checked '(a) the ZIP filter: not read on this Windows build; the filter is checked in tst_diagnostics_bundle'
    } elseif ($filter -match '\*\.zip') {
        Pass "(a) the ComboBox under the file type box's host shows $filter"
    } else {
        Fail "(a) the ComboBox under the file type box's host shows something else ($($filter.Length) characters)"
    }
    # The file name: empty passes only if the box was found and read, and if the same read then sees
    # a probe typed into it, so that "empty" can't be the read of something else. No value is printed.
    $name = Read-HostedControl $dlg 'FileNameControlHost' '1001' $true
    if (-not $name.found) {
        Fail '(a) the file name box (id 1001 under FileNameControlHost) was not found'
        Save-DialogShape $dlg 'FileNameControlHost'
    } elseif (-not $name.read) {
        Fail "(a) the file name box couldn't be read"
        Save-DialogShape $dlg 'FileNameControlHost'
    } elseif ($name.text -ne '') {
        Fail "(a) the file name box holds a name ($($name.text.Length) characters, through $($name.how))"
    } else {
        Pass "(a) the file name box reads empty, through $($name.how)"
        $probe = 'lil-diagcheck-probe'
        $box = Get-NameBox $dlg
        Show-Element $dlg
        try { $box.SetFocus() } catch { }
        # Each character after its own check: a window taking the focus gets none of the rest.
        foreach ($key in [regex]::Matches((Escape-Keys $probe), '\{.\}|.')) { Send-Keys $key.Value $box $dlg 'the file name box' }
        $seen = $null
        $end = (Get-Date).AddSeconds(3)
        while ((Get-Date) -lt $end -and $seen -cne $probe) {
            Start-Sleep -Milliseconds 200
            $seen = (Read-HostedControl $dlg 'FileNameControlHost' '1001' $true).text
        }
        if ($seen -ceq $probe) {
            Pass '(a) the same read sees a probe typed into the box, so that empty was the box'
        } else {
            Fail "(a) the same read doesn't see a probe typed into the box ($(([string]$seen).Length) characters), so empty proves nothing"
            Save-DialogShape $dlg 'FileNameControlHost'
        }
    }
    Cancel-Dialog $dlg
    $closed = { if (-not (Find-Window $script:app.Id $dialogTitle)) { $true } }
    try {
        [void](Wait-For $closed 3 'the dialog to close')
    } catch {
        Rethrow-Stretch $_
        # A first Escape can only close the box's suggestions.
        Cancel-Dialog $dlg
        [void](Wait-For $closed 10 'the dialog to close')
    }
    Start-Sleep -Seconds 2
    # Without it, "no file" could be the read of a folder the core doesn't use.
    $previews = @(Get-ChildItem -LiteralPath (Join-Path $coreBundles 'previews') -Directory -ErrorAction SilentlyContinue)
    Check ($previews.Count -ge 1) "(a) the open preview is in the folder watched for the core's bundles"
    Check ((Get-Listing $coreBundles).Count -eq 0) "(a) cancelled: no file in the core's bundle folder 2 s later (the preview is a folder)"
    Check ((Get-Listing $outDir).Count -eq 0) '(a) cancelled: no file in the folder the file would go to 2 s later'

    # (b) Save.
    $dlg = Open-SaveDialog
    Save-As $dlg $file
    # The dialog only picks the file: the save step's "Save" writes it, once the core has said
    # whether that folder is synced.
    $write = Wait-Enabled 'Save' 30 'the save step''s "Save"'
    Invoke-Element $write 'the save step''s "Save"'
    [void](Wait-For { if (Test-Path -LiteralPath $file) { $true } } 30 'bundle.zip')
    [void](Wait-For { Find-NameStarting 'Saved the diagnostics bundle as ' } 15 'the saved banner')
    Pass '(b) a banner starting "Saved the diagnostics bundle as" shows'
    $r = @(Test-Bundle $file)
    Check ($r.Count -eq 0) "(b) the file is a valid ZIP with the bundle's entries ($($r -join '; '))"
    # Folders too: the core could leave one it worked in.
    $left = @(Get-ChildItem -LiteralPath $outDir -Force | ForEach-Object { $_.Name } | Where-Object { $_ -ne 'bundle.zip' })
    Check ($left.Count -eq 0) "(b) nothing left beside it ($($left -join ', '))"
    Check ((Get-Listing $coreBundles).Count -eq 0) "(b) no bundle in the core's own folder: the core wrote it where you picked"

    # (c) Show in Explorer.
    $show = Wait-For { Find-Named $script:main 'Show in Explorer' } 10 'Show in Explorer'
    $shellWindows = (New-Object -ComObject Shell.Application).Windows().Count
    Invoke-Element $show 'Show in Explorer'
    $window = $null
    try { $window = Wait-For { Find-ExplorerWindow $outDir } 20 'an Explorer window on the temporary folder' } catch { Rethrow-Stretch $_ }
    if (-not $window) {
        Fail '(c) no Explorer window on the temporary folder could be told apart: nothing was closed. Look for one, and close it by hand'
    } else {
        Pass '(c) an Explorer window is on the temporary folder'
        $selected = $null
        for ($i = 0; $i -lt 20 -and -not $selected; ++$i) {
            try {
                $items = $window.Document.SelectedItems()
                if ($items.Count -ge 1) { $selected = $items.Item(0).Name }
            } catch { }
            if (-not $selected) { Start-Sleep -Milliseconds 250 }
        }
        Check ($selected -eq 'bundle.zip' -or $selected -eq 'bundle') "(c) its first selected item is the file ($selected)"
        try {
            $window.Quit()
            [void](Wait-For { if (-not (Find-ExplorerWindow $outDir)) { $true } } 10 'that Explorer window to close')
            Pass '(c) Quit went to that window, and no window is on the folder now'
            $nowOpen = (New-Object -ComObject Shell.Application).Windows().Count
            Check ($nowOpen -eq $shellWindows) "(c) the shell lists as many windows as before Show in Explorer ($shellWindows, then $nowOpen)"
        } catch { Rethrow-Stretch $_; Fail "(c) that Explorer window didn't close: close it by hand ($_)" }
    }

    # (d) Open Backups: the status line's words (the core's `backup.status` line: no destination in
    # this test root), and the panel's own beside them.
    # Not one look: the Explorer window has just closed, and the tree can be moving.
    [void](Wait-For { if ((Count-Named $noBackupsLine) -ge 1) { $true } } 15 'the backup status line')
    Check ((Count-Named $noBackupsLine) -eq 1) '(d) the backup status line is in the UIA tree once: the closed panel''s isn''t'
    $windowsBefore = (App-Windows).Count
    $open = Wait-For { Find-Named $script:main 'Open Backups' } 10 'Open Backups'
    Invoke-Element $open 'Open Backups'
    [void](Wait-For { if ((Count-Named $noBackupsLine) -ge 2) { $true } } 15 'the Backups panel''s empty state')
    Pass "(d) after Open Backups the empty-state sentence shows a second time (the app's windows: $windowsBefore, then $((App-Windows).Count))"

    # (e) A link to a finding that isn't kept, with another panel in front: what a notification's click
    # starts. The second process sends no input: the app itself asks Windows for the front.
    # Counted while Diagnostics is in front: a hidden panel's items aren't in the UIA tree.
    $shown = [bool](Find-Panel 'Diagnostics')
    $gone = Count-Named $goneLine
    Check ($shown -and $gone -eq 0) "(e) before the link: Diagnostics is in front ($shown), and no line in it says a finding is gone ($gone)"
    $how = Open-Panel 'Hardware' '^4' 'Ctrl+4' { if ((Find-Panel 'Hardware') -and -not (Find-Panel 'Diagnostics')) { $true } } 'Hardware in front of Diagnostics'
    Pass "(e) before the link: $how put Hardware in front of Diagnostics"
    $script:main = Find-Main
    $mainWindow = [System.IntPtr]$script:main.Current.NativeWindowHandle
    $hadFront = [LilDiagCheck.Win]::GetForegroundWindow() -eq $mainWindow
    $refused = Count-FrontRefused
    Assert-InStretch
    $script:second = Start-Process -FilePath $image -ArgumentList $link -WorkingDirectory $root -PassThru
    # Held open, so its exit code can be read after it has ended.
    [void]$script:second.Handle
    [void](Wait-For { $script:second.HasExited } 15 'the second lil-image to end by itself')
    Check ($script:second.ExitCode -eq 0) "(e) the second lil-image ended by itself, with exit code $($script:second.ExitCode)"
    [void](Wait-For { Find-Panel 'Diagnostics' } 15 'Diagnostics in front after the link')
    Pass '(e) the link brought Diagnostics in front of Hardware'
    [void](Wait-For { if ((Count-Named $goneLine) -ge 1) { $true } } 15 'the line that the finding is no longer kept')
    Pass "(e) Diagnostics says: $goneLine"
    $front = $false
    try { $front = Wait-For { [LilDiagCheck.Win]::GetForegroundWindow() -eq $mainWindow } 5 'the main window in front' } catch { Rethrow-Stretch $_ }
    if ($front) {
        Pass "(e) the app's main window is in front (before the link: $(if ($hadFront) { 'it was already' } else { 'it was not' }))"
    } elseif ((Count-FrontRefused) -gt $refused) {
        Not-Checked '(e) the main window in front: Windows refused the app the front, so its taskbar button flashes instead'
    } else {
        Fail "(e) the app's main window isn't in front, and its log doesn't say that Windows refused it"
    }

    # (f) A frozen interface. Nothing asks the window anything until the thread is released.
    if (-not (Find-Panel 'Diagnostics')) {
        Fail "(f) Diagnostics isn't in front before the freeze, so what it lists can't be read and the freeze would prove nothing"
    } elseif (Find-NameStarting $frozenTitle) {
        Fail '(f) Diagnostics lists a frozen interface before the freeze: the app froze by itself, so the freeze would prove nothing'
    } else {
        $owner = [uint32]0
        $thread = [LilDiagCheck.Win]::GetWindowThreadProcessId($mainWindow, [ref]$owner)
        if ($thread -eq 0 -or $owner -ne $script:app.Id) { throw "the main window's thread isn't the started lil-image's" }
        $r = Invoke-Freeze $script:app.Id $thread $freezeMs
        Check ($r.said -eq 'held 0 1' -and $r.left -eq 0) "(f) the GUI thread was suspended once for $($freezeMs / 1000) s and resumed once, with nothing left to resume ($($r.said), $($r.left) left)"
        # Its row in the findings list is named by its title, then where it is; its heading is the title.
        [void](Wait-For { Find-NameStarting "$frozenTitle, at the Image app" } 20 'the finding for the frozen interface')
        [void](Wait-For { if ((Count-Named $frozenTitle) -ge 1) { $true } } 5 'that finding''s title')
        Pass "(f) the findings list has it, at the Image app: $frozenTitle"
    }
} catch {
    Fail "the check stopped: $_"
    # What the app showed, and its and the core's logs, for the fix (the test root goes below).
    try {
        New-Item -ItemType Directory -Force $DiagDir | Out-Null
        if ($script:app -and -not $script:app.HasExited) { Save-UiaTree (Join-Path $DiagDir 'uia-tree.txt') }
        $logs = Join-Path $root "local\LILITH-$channel\logs"
        if (Test-Path -LiteralPath $logs) { Copy-MaskedLogs $logs (Join-Path $DiagDir "failure-$script:runStamp-logs") }
        Write-Host "diagnostics in $(Hide-Paths $DiagDir)"
    } catch { Write-Host "the diagnostics weren't saved: $_" }
} finally {
    # It ends by itself once it has handed its link over; one that didn't runs as an app of its own.
    if ($script:second -and -not $script:second.HasExited) {
        Stop-Process -Id $script:second.Id -Force -ErrorAction SilentlyContinue
        Check ($script:second.WaitForExit(5000)) 'cleanup: the second lil-image, which didn''t end by itself, was stopped'
    }
    if ($script:app -and -not $script:app.HasExited) {
        try {
            $wp = $null
            if ($script:main -and $script:main.TryGetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern, [ref]$wp)) { $wp.Close() }
            if (-not $script:app.WaitForExit(10000)) {
                Stop-Process -Id $script:app.Id -Force
                if ($wp) { Fail 'cleanup: lil-image didn''t end within 10 s of closing its window, and was stopped' }
            } elseif ($wp) { Check ($script:app.ExitCode -eq 0) "cleanup: lil-image ended when its window was closed, with exit code $($script:app.ExitCode)" }
        } catch {
            Stop-Process -Id $script:app.Id -Force -ErrorAction SilentlyContinue
            Not-Checked "cleanup: lil-image's exit code: its window couldn't be closed ($_)"
        }
        [void]$script:app.WaitForExit(5000)
        Check $script:app.HasExited 'cleanup: the lil-image this run started has exited'
    }
    # The app's log: a QML error from these panels. Counted, and the first few shown without the
    # temporary folder's name.
    try {
        $log = Get-ChildItem -LiteralPath (Join-Path $root "local\LILITH-$channel\logs") -Filter 'lil-image.*.log' -ErrorAction SilentlyContinue
        if ($log) {
            $lines = @($log | Get-Content)
            $bad = @(Get-PanelErrors $lines)
            Check ($lines.Count -gt 0 -and $bad.Count -eq 0) "no line of the app's log names these panels with an error word ($($bad.Count) of $($lines.Count) lines)"
            $bad | Select-Object -First 3 | ForEach-Object { Write-Host ((Hide-Paths $_) -replace '^(.{300}).*$', '$1…') }
        } else { Fail "the app's log wasn't found" }
    } catch { Fail "the app's log couldn't be read: $_" }
    try { Exit-TestChannel } catch { Fail "cleanup: $_" }
    try { Set-Content -LiteralPath $state -Value 'done' } catch { Fail "cleanup: the pop-up wasn't told: $_" }
}

Write-Host ''
$results | ForEach-Object { Write-Host $_ }
Write-Summary
exit ([int]($failures.Count -gt 0))
