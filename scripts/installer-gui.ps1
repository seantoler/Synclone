<#
.SYNOPSIS
  Helpers to drive the installer's and the uninstaller's windows as a person
  would (F11, F1 and F12 of the 5 Dec retest; D-045). Dot-source this file.

.DESCRIPTION
  The 5 Dec retest found an uninstaller that crashed before its first page
  while every CI step passed, because CI only ran it with /S, which shows
  no pages. These helpers start the programs without /S, read what their
  windows say and press their buttons with window messages (no mouse, no
  keyboard focus needed, so they work on a CI runner).

  NSIS windows: the outer dialog has the buttons (1 = Next/Install/Close,
  2 = Cancel, 3 = Back); the page is an inner dialog of class #32770.
#>

# Time for deadlines and durations: a start time plus a stopwatch, which a
# change of the machine's clock cannot move (after a snapshot was restored
# the test machine's clock jumped between two times 21 hours apart, and a
# wait computed from Get-Date slept for the difference; round of 10 Dec,
# D-063). Times written for people stay on the clock.
if (-not (Get-Command Get-Now -ErrorAction SilentlyContinue)) {
    $script:NowBase = [DateTime]::Now
    $script:NowClock = [Diagnostics.Stopwatch]::StartNew()
    function Get-Now { return $script:NowBase + $script:NowClock.Elapsed }
}

if (-not ('SyncloneGui.Win' -as [type])) {
    Add-Type -Namespace SyncloneGui -Name Win -MemberDefinition @'
    public delegate bool EnumProc(System.IntPtr h, System.IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, System.IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(System.IntPtr p, EnumProc f, System.IntPtr l);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(System.IntPtr h);
    [DllImport("user32.dll")] public static extern System.IntPtr GetDlgItem(System.IntPtr h, int id);
    [DllImport("user32.dll")] public static extern int GetDlgCtrlID(System.IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(System.IntPtr h, System.Text.StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern System.IntPtr SendMessageTimeout(System.IntPtr h, uint m, System.IntPtr w, System.Text.StringBuilder l, uint flags, uint ms, out System.IntPtr r);
    [DllImport("user32.dll")] public static extern System.IntPtr SendMessageTimeout(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l, uint flags, uint ms, out System.IntPtr r);
    [DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);

    public static System.Collections.Generic.List<System.IntPtr> Top(uint pid) {
        var found = new System.Collections.Generic.List<System.IntPtr>();
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) found.Add(h); return true; }, System.IntPtr.Zero);
        return found;
    }
    public static System.Collections.Generic.List<System.IntPtr> Children(System.IntPtr parent) {
        var found = new System.Collections.Generic.List<System.IntPtr>();
        EnumChildWindows(parent, (h, l) => { found.Add(h); return true; }, System.IntPtr.Zero);
        return found;
    }
    public static string Text(System.IntPtr h) {
        var s = new System.Text.StringBuilder(2048); System.IntPtr r;
        SendMessageTimeout(h, 0x000D, (System.IntPtr)s.Capacity, s, 2, 2000, out r); // WM_GETTEXT
        return s.ToString();
    }
    public static string Class(System.IntPtr h) {
        var s = new System.Text.StringBuilder(256); GetClassName(h, s, s.Capacity); return s.ToString();
    }
    public static long Send(System.IntPtr h, uint m, long w) {
        System.IntPtr r; SendMessageTimeout(h, m, (System.IntPtr)w, System.IntPtr.Zero, 2, 2000, out r); return r.ToInt64();
    }
'@
}

# The uninstaller copies itself to %TEMP%\~nsu*.tmp\Un.exe and runs from
# there (so that it can delete its own folder); the program that was started
# exits at once. Returns the process that shows the window, or $null.
function Find-UninstallerProcess([datetime]$since) {
    Get-Process -Name 'Un' -ErrorAction SilentlyContinue |
        Where-Object { $_.StartTime -ge $since } |
        Sort-Object StartTime -Descending | Select-Object -First 1
}

# The visible NSIS window of a process (title given as a wildcard), or zero.
function Get-SetupWindow([int]$processId, [string]$title) {
    foreach ($h in [SyncloneGui.Win]::Top($processId)) {
        if ([SyncloneGui.Win]::Class($h) -eq '#32770' -and [SyncloneGui.Win]::Text($h) -like $title) { return $h }
    }
    [IntPtr]::Zero
}

# Any other visible window of the process (a message box), as its texts.
function Get-OtherWindowText([int]$processId, [IntPtr]$main) {
    foreach ($h in [SyncloneGui.Win]::Top($processId)) {
        if ($h -ne $main) {
            return (@([SyncloneGui.Win]::Text($h)) + @([SyncloneGui.Win]::Children($h) | ForEach-Object { [SyncloneGui.Win]::Text($_) }) | Where-Object { $_ }) -join ' | '
        }
    }
    $null
}

# Everything the window says now: the texts of its visible controls.
function Get-PageText([IntPtr]$window) {
    @([SyncloneGui.Win]::Children($window) |
        Where-Object { [SyncloneGui.Win]::IsWindowVisible($_) } |
        ForEach-Object { [SyncloneGui.Win]::Text($_) } | Where-Object { $_ })
}

# A visible control of the window by its text (wildcard), or zero.
function Find-Control([IntPtr]$window, [string]$text) {
    foreach ($h in [SyncloneGui.Win]::Children($window)) {
        if ([SyncloneGui.Win]::IsWindowVisible($h) -and [SyncloneGui.Win]::Text($h) -like $text) { return $h }
    }
    [IntPtr]::Zero
}

function Test-Checked([IntPtr]$control) { [SyncloneGui.Win]::Send($control, 0x00F0, 0) -eq 1 }      # BM_GETCHECK
function Set-Checked([IntPtr]$control, [bool]$on) { [void][SyncloneGui.Win]::Send($control, 0x00F1, [int]$on) } # BM_SETCHECK

# Press one of the outer dialog's buttons (1 = Next/Install/Uninstall/Close/
# Finish, 2 = Cancel) once it is enabled. Returns the button's text.
function Push-Button([IntPtr]$window, [int]$id, [int]$timeoutSec = 30) {
    $b = [SyncloneGui.Win]::GetDlgItem($window, $id)
    $until = (Get-Now).AddSeconds($timeoutSec)
    while (-not ([SyncloneGui.Win]::IsWindowEnabled($b) -and [SyncloneGui.Win]::IsWindowVisible($b))) {
        if ((Get-Now) -gt $until) { throw "button $id of the window stayed disabled for $timeoutSec s" }
        Start-Sleep -Milliseconds 200
    }
    $text = [SyncloneGui.Win]::Text($b)
    [void][SyncloneGui.Win]::PostMessage($window, 0x0111, [IntPtr]$id, $b) # WM_COMMAND, BN_CLICKED
    $text
}

# Wait for a process's NSIS window. Throws if the process ends first: that
# is F11, "the uninstaller does nothing".
function Wait-SetupWindow($process, [string]$title, [string]$what, [int]$timeoutSec = 60) {
    $until = (Get-Now).AddSeconds($timeoutSec)
    while ((Get-Now) -lt $until) {
        $w = Get-SetupWindow $process.Id $title
        if ($w -ne [IntPtr]::Zero) { return $w }
        if ($process.HasExited) { throw "FAILED: $what ended without showing a window (exit code $($process.ExitCode))" }
        Start-Sleep -Milliseconds 200
    }
    throw "FAILED: $what showed no window in $timeoutSec s"
}

# Start the uninstaller the way Settings > Installed apps does (its
# UninstallString, nothing added) and wait for its first page. Returns the
# process and the window. $inPlace adds _?=<folder>, for a copy that is not
# installed (a local check).
function Start-Uninstaller([string]$uninstaller, [string]$inPlace) {
    $since = (Get-Now).AddSeconds(-1)
    if ($inPlace) {
        $p = Start-Process $uninstaller -ArgumentList "_?=$inPlace" -PassThru
    } else {
        $first = Start-Process $uninstaller -PassThru
        $p = $null
        $until = (Get-Now).AddSeconds(30)
        while (-not $p -and (Get-Now) -lt $until) {
            $p = Find-UninstallerProcess $since
            if (-not $p) { Start-Sleep -Milliseconds 200 }
        }
        if (-not $p) {
            $first.WaitForExit(5000) | Out-Null
            throw "FAILED: the uninstaller ended without showing a window (exit code $($first.ExitCode))"
        }
    }
    $w = Wait-SetupWindow $p '*Uninstall*' 'the uninstaller'
    # The page is drawn a moment after the window.
    $until = (Get-Now).AddSeconds(15)
    while (-not (Get-PageText $w) -and (Get-Now) -lt $until) {
        if ($p.HasExited) { throw "FAILED: the uninstaller ended while drawing its first page (exit code $($p.ExitCode))" }
        Start-Sleep -Milliseconds 200
    }
    Start-Sleep -Milliseconds 500
    if ($p.HasExited) { throw "FAILED: the uninstaller ended while drawing its first page (exit code $($p.ExitCode))" }
    @{ Process = $p; Window = $w }
}
