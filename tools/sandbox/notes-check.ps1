<#
.SYNOPSIS
  The hands-off check of Point and note in the deployed lil-image, against a test-channel core:
    pwsh -NoProfile -File tools/sandbox/notes-check.ps1 [-DryRun]

.DESCRIPTION
  What only a real window can show (plan 4e, Task 13): real keys and a real mouse reach the shim's
  picker, and a draft lands in the note folder (QA-091, QA-092, QA-094). The offscreen tests prove
  the rules; this proves the deployed build does it, and saves two grabs for the owner's look.
  1. The hands-off pop-up (tools/sandbox/hands-off.ps1: 10 s of warning, then a countdown).
  2. A test channel under a new temporary root (LIL_CHANNEL=test-notescheck, LIL_TEST_ROOT) and a
     workspace made through `lil`. Then the deployed lil-image on that channel, driven through UI
     Automation and real keys and clicks, which go only to the app's window while it is in front and
     under the point. The steps, each a line of the plan this script prints first:
       Ctrl+Shift+N starts pointing; the pointer on the top bar's app name outlines it (a grab);
       a click points at it, and the note box opens with the keyboard in its text;
       "check: rename nothing" typed (a grab), then "Save for later": the note box closes;
       the draft folder: one `dn_` folder under the test channel's dev-notes, whose note.json holds
       the text, no send time and one pointed part in the top bar with a repo-relative source, whose
       state.json says draft, and whose pictures are there.
     Nothing is sent, so no run starts and `claude` is never called.
  3. lil-image is closed, the test cores stopped (only PIDs recorded here), the test channel's registry
     keys, temporary root (the note with it) and Qt cache folder removed, and the pop-up told it is
     done. The grabs stay in -GrabDir. Exit 0 only when every check passed and the cleanup was complete.
  Every `lil` call is limited to 30 s (sandbox-common.ps1's Invoke-LilTimed), and no input or wait goes
  on past the pop-up's cap less 30 s.
  -DryRun prints the plan and runs the self-tests (the input guards, the flat-colour check, the draft
  folder's reader on a good and a bad folder) with no pop-up, no core, no window and no input: it
  starts nothing.
#>
param(
    # The repository whose build/dev/deploy is checked: by default this script's own.
    [string]$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path,
    [string]$Deploy = '',
    # Where the grabs go: by default build\dev\notes-check.
    [string]$GrabDir = '',
    # Where a failed run leaves the app's logs: by default build\dev\notes-check\diag.
    [string]$DiagDir = '',
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
if (-not $Deploy) { $Deploy = Join-Path $Repo 'build\dev\deploy' }
if (-not $GrabDir) { $GrabDir = Join-Path $Repo 'build\dev\notes-check' }
if (-not $DiagDir) { $DiagDir = Join-Path $GrabDir 'diag' }
$lil = Join-Path $Deploy 'lil.exe'
$image = Join-Path $Deploy 'lil-image.exe'
$results = [System.Collections.Generic.List[string]]::new()
$failures = [System.Collections.Generic.List[string]]::new()
function Pass([string]$what) { $what = Hide-Paths $what; $results.Add("PASS $what"); Write-Host "PASS $what" }
function Fail([string]$what) { $what = Hide-Paths $what; $failures.Add($what); $results.Add("FAIL $what"); Write-Host "FAIL $what" }
function Check([bool]$ok, [string]$what) { if ($ok) { Pass $what } else { Fail $what } }
# Invoke-LilTimed, the stretch's deadline, Retry-Walk, Hide-Paths, Assert-Gone and the masked log copy.
. (Join-Path $PSScriptRoot 'sandbox-common.ps1')
Add-Type -AssemblyName System.Drawing

$noteText = 'check: rename nothing'

# --- The plan ------------------------------------------------------------------------------------
$plan = @(
    'the hands-off pop-up: 10 s of warning, then about 90 s',
    'a test channel under a new temporary root; a workspace through lil',
    'lil-image starts on the test channel; the top bar says the core is connected',
    'Ctrl+Shift+N starts pointing; the pointer on the top bar''s app name outlines it: grab 1-pointing.png, not one flat colour',
    'a click points at it: the note box opens with the keyboard in its text',
    "`"$noteText`" typed: grab 2-note-box.png, not one flat colour; then `"Save for later`": the note box closes",
    'the draft folder: one dn_ folder under the test channel''s dev-notes; note.json has the text, no send time and one pointed part in the top bar with a repo-relative source; state.json says draft; the pictures it names are there',
    'cleanup: lil-image closed, the test cores stopped, the channel''s keys, root (the note with it) and Qt cache removed; the pop-up told it is done'
)
$left = @(
    'the outline''s look and the note box''s place beside the part (grabs 1 and 2, by eye)',
    '"Send" and the small run it starts (it runs the real claude, which no check runs)',
    'pointing in a floating dock window and the confirmation window (Task 6''s picks_in_a_floating_dock_window, offscreen)'
)
function Write-Plan {
    $i = 0
    foreach ($p in $plan) { ++$i; Write-Host ("PLAN {0,2}. {1}" -f $i, $p) }
    foreach ($l in $left) { Write-Host "LEFT for the owner's look: $l" }
}

# --- The test channel ------------------------------------------------------------------------
$channel = 'test-notescheck'
$root = Join-Path ([IO.Path]::GetTempPath()) ("lil-notescheck-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
# Env::dev_notes_dir() on the test channel: <local root>\LILITH-<channel>\dev-notes.
$notesDir = Join-Path $root "local\LILITH-$channel\dev-notes"
$corePids = [System.Collections.Generic.HashSet[int]]::new()
# --- The draft folder ----------------------------------------------------------------------------
# What is wrong with the notes under `dir`, as a list of words (empty when nothing is): exactly one
# note folder `dn_` + 12 lowercase hex characters, a draft (state.json) of the text `text` with no
# send time, one pointed part in the top bar (a `TopBar` step in its label path, or a declaration of
# or in TopBar.qml), every source path repo-relative (no drive, no `file:`, no backslash: P4e-R4a),
# and the pictures note.json names in the folder. Returns {Id, Problems}.
function Get-DraftProblems([string]$dir, [string]$text) {
    $problems = [System.Collections.Generic.List[string]]::new()
    $id = ''
    $folders = @(Get-ChildItem -LiteralPath $dir -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Name -like 'dn_*' })
    if ($folders.Count -ne 1) {
        $problems.Add("$($folders.Count) note folders, not one")
        return [pscustomobject]@{ Id = $id; Problems = $problems }
    }
    $folder = $folders[0].FullName
    $id = $folders[0].Name
    if ($id -cnotmatch '^dn_[0-9a-f]{12}$') { $problems.Add("the id $id is not dn_ and 12 lowercase hex characters") }
    $noteFile = Join-Path $folder 'note.json'
    $stateFile = Join-Path $folder 'state.json'
    if (-not (Test-Path -LiteralPath $noteFile)) { $problems.Add('no note.json') }
    if (-not (Test-Path -LiteralPath $stateFile)) { $problems.Add('no state.json') }
    if ($problems.Count -gt 0) { return [pscustomobject]@{ Id = $id; Problems = $problems } }
    $note = Get-Content -Raw -LiteralPath $noteFile | ConvertFrom-Json -DateKind String
    $state = Get-Content -Raw -LiteralPath $stateFile | ConvertFrom-Json -DateKind String
    if ($note.schema -ne 1) { $problems.Add("schema $($note.schema), not 1") }
    if ($note.id -cne $id) { $problems.Add("note.json's id $($note.id) is not its folder's") }
    if ($note.text -cne $text) { $problems.Add("the text is '$($note.text)'") }
    if ($null -ne $note.sent_utc) { $problems.Add("sent_utc is $($note.sent_utc), not null") }
    if ($state.state -cne 'draft') { $problems.Add("state.json says $($state.state), not draft") }
    $picks = @($note.picks)
    if ($picks.Count -ne 1) {
        $problems.Add("$($picks.Count) pointed parts, not one")
    } else {
        $pick = $picks[0]
        $locs = @(@($pick.source) + @($pick.chain) | Where-Object { $null -ne $_ })
        $inBar = (@($pick.label_path) -contains 'TopBar') -or
                 [bool](@($locs | Where-Object { $_.qml_type -ceq 'TopBar' -or $_.file -clike '*/shell/TopBar.qml' }).Count)
        if (-not $inBar) { $problems.Add("the pointed part is not in the top bar (label path: $(@($pick.label_path) -join ' / '))") }
        if ($null -eq $pick.source) { $problems.Add('the pointed part has no source') }
        foreach ($loc in $locs) {
            $f = [string]$loc.file
            if ($f -match '^[A-Za-z]:' -or $f -like 'file:*' -or $f.Contains('\')) { $problems.Add("a source path is not repo-relative: $f") }
        }
    }
    $pictures = @(@($note.windows | ForEach-Object { $_.file }) + @($picks | ForEach-Object { $_.crop }) | Where-Object { $_ })
    if ($pictures.Count -eq 0) { $problems.Add('note.json names no picture') }
    foreach ($p in $pictures) {
        if (-not (Test-Path -LiteralPath (Join-Path $folder $p))) { $problems.Add("$p is not in the folder") }
    }
    return [pscustomobject]@{ Id = $id; Problems = $problems }
}
# The reader on a folder made here: a good draft passes; a sent one with a local source path, another
# text and a missing crop fails on each.
function Test-DraftReader {
    $dir = Join-Path $root 'self-test-notes'
    $folder = Join-Path $dir 'dn_0123456789ab'
    New-Item -ItemType Directory -Force $folder | Out-Null
    $source = [ordered]@{ file = 'apps/lil-ui-kit/qml/shell/TopBar.qml'; line = 480; column = 13; qml_type = 'Text'; unmapped = $false }
    $bar = [ordered]@{ file = 'apps/lil-ui-kit/qml/shell/ShellWindow.qml'; line = 424; column = 9; qml_type = 'TopBar'; unmapped = $false }
    $note = [ordered]@{
        schema = 1; id = 'dn_0123456789ab'; sent_utc = $null; app = 'lil-image'; kind = 'change'; text = $noteText
        picks = @([ordered]@{ label_path = @('ShellWindow', 'TopBar', 'appName'); source = $source; chain = @($source, $bar); window = 1; crop = 'pick-1.png' })
        windows = @([ordered]@{ file = 'window-1.png'; picture_rects = @() })
    }
    $write = { param($n, $s) Set-Content -LiteralPath (Join-Path $folder 'note.json') -Value ($n | ConvertTo-Json -Depth 8); Set-Content -LiteralPath (Join-Path $folder 'state.json') -Value (@{ state = $s } | ConvertTo-Json) }
    & $write $note 'draft'
    foreach ($p in 'window-1.png', 'pick-1.png') { Set-Content -LiteralPath (Join-Path $folder $p) -Value 'png' }
    $good = Get-DraftProblems $dir $noteText
    Check ($good.Problems.Count -eq 0) "self-test: a good draft folder reads as good$(if ($good.Problems.Count) { ' (' + ($good.Problems -join '; ') + ')' })"
    $note.sent_utc = '2026-01-01T00:00:00Z'
    $note.text = 'something else'
    $note.picks[0].source = [ordered]@{ file = (Join-Path $root 'TopBar.qml'); line = 1; column = 1; qml_type = 'Text'; unmapped = $true }
    & $write $note 'queued'
    Remove-Item -LiteralPath (Join-Path $folder 'pick-1.png')
    $bad = Get-DraftProblems $dir $noteText
    Check ($bad.Problems.Count -eq 5) "self-test: a bad draft folder fails on each of its 5 faults ($($bad.Problems.Count): $($bad.Problems -join '; '))"
    New-Item -ItemType Directory -Force (Join-Path $dir 'dn_ba9876543210') | Out-Null
    $two = Get-DraftProblems $dir $noteText
    Check ($two.Problems.Count -eq 1 -and $two.Problems[0] -like '2 note folders*') 'self-test: two note folders read as wrong'
}

# --- Pictures: the flat-colour check -------------------------------------------------------------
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
    $g = [System.Drawing.Graphics]::FromImage($flat)
    $brush = [System.Drawing.Drawing2D.LinearGradientBrush]::new([System.Drawing.Point]::new(0, 0), [System.Drawing.Point]::new(320, 200),
                                                                  [System.Drawing.Color]::Navy, [System.Drawing.Color]::Orange)
    $g.FillRectangle($brush, 0, 0, 320, 200)
    $brush.Dispose()
    $g.Dispose()
    $n = Get-SampledColours $flat
    $flat.Dispose()
    Check ($n -ge 8) "self-test: a gradient is not flat ($n colours sampled)"
}

Add-WindowInput

if ($DryRun) {
    Write-Plan
    # This deploy's core and app processes: what a dry run must not add to. (Other checkouts' are theirs.)
    $ours = { @(Get-Process -Name 'lil-core', 'lil-image' -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($Deploy, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { $_.Id }) }
    $before = & $ours
    Test-InputGuards
    try {
        Enter-TestChannel
        Assert-ChannelFree
        Pass 'dry run: the test channel isn''t taken'
        Test-FlatCheck
        Test-DraftReader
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
$state = Start-HandsOff 'checks Point and note (points at the top bar and saves a note for later)' 90 300

# --- 2. The check --------------------------------------------------------------------------------
Use-Automation
# The main window as the app draws it (PrintWindow with PW_RENDERFULLCONTENT, so the pop-up on top
# isn't in it, and the picker's outline, an item in the window, is). Saved as `name` in -GrabDir; it
# must not be one flat colour.
function Save-Grab([string]$name) {
    Assert-InStretch
    $hwnd = [System.IntPtr]$script:main.Current.NativeWindowHandle
    if ($hwnd -eq [System.IntPtr]::Zero) { Fail "grab ${name}: the window has no handle"; return }
    $r = [LilNotesCheck.Win+RECT]::new()
    [void][LilNotesCheck.Win]::GetWindowRect($hwnd, [ref]$r)
    $bmp = [System.Drawing.Bitmap]::new([Math]::Max(1, $r.Right - $r.Left), [Math]::Max(1, $r.Bottom - $r.Top))
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    $ok = [LilNotesCheck.Win]::PrintWindow($hwnd, $hdc, 2)
    $g.ReleaseHdc($hdc)
    $g.Dispose()
    New-Item -ItemType Directory -Force $GrabDir | Out-Null
    $bmp.Save((Join-Path $GrabDir $name), [System.Drawing.Imaging.ImageFormat]::Png)
    $colours = Get-SampledColours $bmp
    $bmp.Dispose()
    Check ($ok -and $colours -ge 8) "grab $name saved, not one flat colour ($colours colours sampled)"
}
$script:app = $null
$script:main = $null
try {
    Enter-TestChannel
    Assert-ChannelFree
    $ws = Join-Path $root 'places\atelier'
    [void](Invoke-Lil @('workspace', 'init', $ws, '--default'))
    [void](Get-CorePid)

    Start-App
    Pass 'lil-image is connected to the test core'

    # Pointing, started from the keyboard; the pointer on the top bar's app name.
    $box = Point-AtAppName -Before { Save-Grab '1-pointing.png' }
    Pass 'a click on the top bar points at it, and the note box opens'
    Start-Sleep -Milliseconds 500
    $focus = Get-FocusName
    Check ($focus -eq 'Note text') "the keyboard is in the note's text (on '$focus')"

    # The note, saved for later. The picker swallows presses for a double-click's time after a
    # pick: the wait above and the typing outlast it.
    Send-Keys $noteText
    Start-Sleep -Milliseconds 500
    Save-Grab '2-note-box.png'
    Click-Element (Wait-For { Find-NameStarting 'Save for later' $CT::Button } 10 'Save for later')
    Start-Sleep -Milliseconds 500
    Assert-Gone 'Note text' '"Save for later" closes the note box' -Exact

    # The draft folder.
    $draft = Get-DraftProblems $notesDir $noteText
    Check ($draft.Problems.Count -eq 0) "the draft folder $($draft.Id) holds the note as a draft, pointing at the top bar ($(if ($draft.Problems.Count) { $draft.Problems -join '; ' } else { 'as expected' }))"
} catch {
    Fail "the notes check stopped: $_"
    try {
        $logs = Join-Path $root "local\LILITH-$channel\logs"
        if (Test-Path -LiteralPath $logs) { Copy-MaskedLogs $logs (Join-Path $DiagDir "failure-$script:runStamp-logs") }
        Write-Host "diagnostics in $(Hide-Paths $DiagDir)"
    } catch { Write-Host "the diagnostics weren't saved: $_" }
} finally {
    try { Close-App } catch { Fail "cleanup: closing lil-image: $_" }
    try { Exit-TestChannel } catch { Fail "cleanup: $_" }
    try { Set-Content -LiteralPath $state -Value 'done' } catch { Write-Host "note: the pop-up wasn't told: $_" }
}

Write-Host ''
$results | ForEach-Object { Write-Host $_ }
Write-Host "grabs in $(Hide-Paths $GrabDir)"
Write-Host ("{0} passed, {1} failed" -f ($results.Count - $failures.Count), $failures.Count)
exit ([int]($failures.Count -gt 0))
