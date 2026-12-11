<#
.SYNOPSIS
  The steps of the manual page that a script can do after all, on the
  desktop of the test account: it works File Explorer's own menus and
  windows as a person would and looks at the result (DECISIONS.md D-054).

.DESCRIPTION
  Run it in the test account's own desktop session (not a background
  one), after retest.ps1, with nobody at the keyboard: it opens Explorer
  windows, presses keys and reads menus.

    powershell -ExecutionPolicy Bypass -File desktop-checks.ps1

  It makes the folder _retest-manual in each test drive (through
  retest.ps1 -PrepareManual, with that script's guards), and removes it at
  the end. Per drive:

    D1  Explorer's Home, opened three times (once with large icons),
        downloads nothing
    D2  Send to > Compressed (zipped) folder on a cloud-only file
    D3  the same on two files and a picture at once
    D4  Windows 11's own Compress to > ZIP file
    D5  the three status icons, and the arrows-then-check of a new file
    D6  "What needs attention" with two items: the Close button is in view
    D9  Drime only: an edit saved in the website's own editor (worked in
        Edge, in the session already signed in) arrives; and with an edit
        waiting on this PC it makes a conflict copy and the website keeps
        its own text

  and once:

    D7  Windows Security's protection history has nothing about Synclone
    D8  the navigation pane has one Synclone entry

  Each ends as PASS, FAIL, INCONCLUSIVE or SKIP, as in retest.ps1. A
  picture of the screen is kept for every step, beside report.txt.

.PARAMETER WholeCloud
  The test drives are whole clouds of accounts marked as made for testing
  (see retest.ps1).

.PARAMETER Only
  Run only these checks (D1 to D9).
#>
param(
    [string[]]$Drives,
    [switch]$WholeCloud,
    [string]$OutRoot,
    [string[]]$Only,
    [switch]$KeepFiles
)
$ErrorActionPreference = 'Stop'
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
# powershell -File hands "a,b" over as one word.
if ($Only) { $Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
if ($Drives) { $Drives = @($Drives | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing, System.IO.Compression.FileSystem
Add-Type -Namespace SyncloneDesk -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
[DllImport("user32.dll")] public static extern short VkKeyScan(char c);
[DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern void SHAddToRecentDocs(uint flags, string path);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
'@

$script:Stamp = (Get-Date).ToString('yyyyMMdd-HHmmss')
if (-not $OutRoot) { $OutRoot = $env:PUBLIC }
$script:OutDir = Join-Path $OutRoot "synclone-desktop-checks-$($script:Stamp)"
[void](New-Item -ItemType Directory -Path $script:OutDir -Force)
$script:Results = New-Object System.Collections.ArrayList
$script:Folder = '_retest-manual'
$script:Shots = 0
$script:StartedAt = Get-Now
$kit = $PSScriptRoot

function Say([string]$t) { Write-Host "$((Get-Date).ToString('HH:mm:ss'))  $t" }

function Ask([string]$method, $params, [int]$timeoutSec = 120) {
    $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', "synclone-$($env:USERNAME -replace '[^A-Za-z0-9_\-]', '')", [System.IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect(5000)
        if ($null -eq $params) { $params = @{} }
        $bytes = [Text.Encoding]::UTF8.GetBytes((@{ jsonrpc = '2.0'; id = 1; method = $method; params = $params } | ConvertTo-Json -Compress -Depth 8) + "`n")
        $pipe.Write($bytes, 0, $bytes.Length); $pipe.Flush()
        $reader = New-Object System.IO.StreamReader($pipe, [Text.Encoding]::UTF8)
        while ($true) {
            $task = $reader.ReadLineAsync()
            if (-not $task.Wait($timeoutSec * 1000)) { throw "no answer to $method in $timeoutSec s" }
            $line = $task.Result
            if ($null -eq $line) { throw "no answer to $method" }
            $msg = $line | ConvertFrom-Json
            if ($msg.method -eq 'event') { continue }
            if ($msg.error) { throw "${method}: $($msg.error.message)" }
            return $msg.result
        }
    } finally { $pipe.Dispose() }
}

function Assert([bool]$Ok, [string]$Message) { if (-not $Ok) { throw $Message } }

function Wait-For([scriptblock]$Test, [int]$Seconds, [string]$What) {
    $until = (Get-Now).AddSeconds($Seconds)
    while ($true) {
        $v = & $Test
        if ($v) { return $v }
        if ((Get-Now) -gt $until) { throw "waited $Seconds s for $What" }
        Start-Sleep -Milliseconds 500
    }
}

# A picture of the whole screen, numbered, named after the step.
function Save-Screen([string]$Name) {
    try {
        $script:Shots++
        $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
        $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
        $file = Join-Path $script:OutDir ("{0:00} {1}.png" -f $script:Shots, ($Name -replace '[\\/:*?"<>|]', '-'))
        $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose(); $bmp.Dispose()
    } catch { }
}

function Add-Result([string]$Id, [string]$Drive, [string]$Status, [double]$Seconds, [string]$Title, [string]$Reason, [string[]]$Context) {
    [void]$script:Results.Add(@{ Id = $Id; Drive = $Drive; Status = $Status; Seconds = $Seconds; Title = $Title; Reason = $Reason; Context = @($Context) })
    Say ("{0}  {1,-4} {2,-26} {3,6:0.0}s  {4}" -f $Status, $Id, $Drive, $Seconds, $Title)
    if ($Status -ne 'PASS' -and $Reason) { Write-Host "             $Reason" }
}

# What Synclone's own log said since a moment: its warnings, shortened.
function Get-LogWarnings([datetime]$Since, [int]$Max = 4) {
    try {
        $log = Join-Path "$((Ask 'settings.get' @{}).state_dir)" 'logs\daemon.log'
        $fs = [IO.File]::Open($log, 'Open', 'Read', 'ReadWrite,Delete')
        try {
            if ($fs.Length -gt 400KB) { [void]$fs.Seek(-400KB, 'End') }
            $text = (New-Object IO.StreamReader($fs)).ReadToEnd()
        } finally { $fs.Dispose() }
        $from = $Since.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss')
        $lines = @($text -split "`r?`n" | ForEach-Object { $_ -replace "$([char]27)\[[0-9;]*m", '' } | Where-Object { $_ -match '^\d{4}-\d\d-\d\dT' -and $_.Substring(0, 19) -ge $from -and $_ -match '\s(WARN|ERROR)\s' })
        $seen = @{}; $out = @()
        foreach ($l in $lines) {
            $body = ($l -replace '^\S+\s+', '')
            if ($body.Length -gt 260) { $body = $body.Substring(0, 260) + '...' }
            if (-not $seen.ContainsKey($body)) { $seen[$body] = $true; $out += "log: $body" }
        }
        return @($out | Select-Object -Last $Max)
    } catch { return @() }
}

function Test-Wanted([string]$Id) { return (-not $Only) -or ($Only -contains $Id) -or ($Only -contains ($Id -replace '[a-z]+$', '')) }

# A throw whose text starts with one of these is not a failure.
function Invoke-Check([string]$Id, [string]$Drive, [string]$Title, [scriptblock]$Body) {
    if (-not (Test-Wanted $Id)) { return }
    $t = Get-Now
    try {
        & $Body
        Add-Result $Id $Drive 'PASS' ((Get-Now) - $t).TotalSeconds $Title ''
    } catch {
        $m = "$($_.Exception.Message)"
        Save-Screen "$Id $Drive stopped"
        if ($m -like 'SKIP: *') { Add-Result $Id $Drive 'SKIP' ((Get-Now) - $t).TotalSeconds $Title $m.Substring(6) }
        elseif ($m -like 'INCONCLUSIVE: *') { Add-Result $Id $Drive 'INCONCLUSIVE' ((Get-Now) - $t).TotalSeconds $Title $m.Substring(14) }
        else { Add-Result $Id $Drive 'FAIL' ((Get-Now) - $t).TotalSeconds $Title $m (Get-LogWarnings $t) }
    } finally { Close-Leftovers }
}

# ----------------------------------------------------------------- files

# The rclone Synclone ships, with the account's sign-ins. Returns its exit
# code; what it prints is dropped (an error line must not stop the script).
function Invoke-Cloud([string[]]$Arguments) {
    $exe = Join-Path (Split-Path (Get-Process Synclone | Select-Object -First 1).Path -Parent) 'rclone.exe'
    $old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    try { $null = $null | & $exe @Arguments --retries 1 --timeout 60s 2>&1; return $LASTEXITCODE } finally { $ErrorActionPreference = $old }
}

function Test-CloudOnly([string]$Path) { return (([int][IO.File]::GetAttributes($Path)) -band 0x400000) -ne 0 }

function Get-Icon([string]$Path) {
    try {
        $sh = New-Object -ComObject Shell.Application
        $v = $sh.NameSpace((Split-Path $Path -Parent)).ParseName((Split-Path $Path -Leaf)).ExtendedProperty('System.StorageProviderState')
        if ($null -eq $v -or "$v" -eq '') { return 0 }
        return [int]$v
    } catch { return -1 }
}

function Get-IconName([int]$i) {
    switch ($i) { 0 { 'no icon' } 1 { 'the cloud icon' } 2 { 'the outlined check' } 3 { 'the solid check' } { $_ -in 4, 5, 6 } { 'the sync arrows' } 7 { 'the error icon' } default { "state $i" } }
}

function Set-CloudOnly([string]$Path) {
    if (Test-CloudOnly $Path) { return }
    $o = & (Join-Path $env:SystemRoot 'System32\attrib.exe') +U -P $Path 2>&1 | Out-String
    if ($o.Trim()) { throw "Free up space on $(Split-Path $Path -Leaf) was refused: $($o.Trim())" }
    [void](Wait-For { Test-CloudOnly $Path } 30 "$(Split-Path $Path -Leaf) to be cloud-only again")
}

# Recent activity lines that say this file was downloaded.
function Get-Downloads([string]$Name) {
    $items = @(Ask 'activity' @{ limit = 400 })
    return @($items | Where-Object { "$($_.message)" -like "Downloaded*$Name*" })
}

# What rclone prints for a call (a listing, a file's text); $null when it fails.
function Read-Cloud([string[]]$Arguments) {
    $exe = Join-Path (Split-Path (Get-Process Synclone | Select-Object -First 1).Path -Parent) 'rclone.exe'
    $old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    try { $o = $null | & $exe @Arguments --retries 1 --timeout 60s 2>$null | Out-String; if ($LASTEXITCODE -ne 0) { return $null }; return $o } finally { $ErrorActionPreference = $old }
}

# -------------------------------------------------------------- windows

function Get-ExplorerWindows {
    $sh = New-Object -ComObject Shell.Application
    return @($sh.Windows() | Where-Object { $_ -and "$($_.FullName)" -like '*\explorer.exe' })
}

function Close-ExplorerWindows {
    foreach ($w in Get-ExplorerWindows) { try { $w.Quit() } catch { } }
    Start-Sleep -Milliseconds 800
}

# Keys go in as a keyboard's would (SendKeys is refused in a session
# started by a scheduled task). Names: SHIFT+F10, APPS, ESC, ENTER.
function Send-Key([string]$Key) {
    $codes = @{ 'ESC' = 0x1B; 'ENTER' = 0x0D; 'RIGHT' = 0x27; 'DOWN' = 0x28; 'APPS' = 0x5D; 'F10' = 0x79; 'SHIFT' = 0x10; 'ALT' = 0x12; 'CTRL' = 0x11; 'END' = 0x23; 'BACK' = 8; 'S' = 0x53; 'W' = 0x57 }
    $parts = @($Key -split '\+')
    foreach ($k in $parts) { [SyncloneDesk.Win]::keybd_event([byte]$codes[$k], 0, 0, [UIntPtr]::Zero) }
    [array]::Reverse($parts)
    foreach ($k in $parts) { [SyncloneDesk.Win]::keybd_event([byte]$codes[$k], 0, 2, [UIntPtr]::Zero) }
    Start-Sleep -Milliseconds 300
}

# Letters, as typed.
function Send-Text([string]$Text) {
    foreach ($c in $Text.ToCharArray()) {
        $v = [SyncloneDesk.Win]::VkKeyScan($c); $vk = [byte]($v -band 0xFF); $shift = ($v -band 0x100) -ne 0
        if ($shift) { [SyncloneDesk.Win]::keybd_event(0x10, 0, 0, [UIntPtr]::Zero) }
        [SyncloneDesk.Win]::keybd_event($vk, 0, 0, [UIntPtr]::Zero); [SyncloneDesk.Win]::keybd_event($vk, 0, 2, [UIntPtr]::Zero)
        if ($shift) { [SyncloneDesk.Win]::keybd_event(0x10, 0, 2, [UIntPtr]::Zero) }
        Start-Sleep -Milliseconds 50
    }
}

function Set-Foreground([IntPtr]$Handle, [switch]$NoKeys) {
    [void][SyncloneDesk.Win]::ShowWindow($Handle, 9)
    if ($NoKeys) { [void][SyncloneDesk.Win]::SetForegroundWindow($Handle); Start-Sleep -Milliseconds 400; return }
    # Windows lets a program take the foreground only right after input:
    # a tap on Alt is that input.
    Send-Key 'ALT'
    [void][SyncloneDesk.Win]::SetForegroundWindow($Handle)
    Send-Key 'ALT'  # once more: it closes the menu bar the first tap may have opened
    Start-Sleep -Milliseconds 400
}

# An Explorer window on a folder, with these files selected and the
# keyboard in its list.
function Open-Folder([string]$Folder, [string[]]$Select) {
    Close-ExplorerWindows
    Start-Process explorer.exe -ArgumentList "`"$Folder`""
    $w = Wait-For {
        @(Get-ExplorerWindows | Where-Object { try { $_.Document.Folder.Self.Path -eq $Folder } catch { $false } }) | Select-Object -First 1
    } 30 "an Explorer window on $Folder"
    Start-Sleep -Seconds 2
    Set-Foreground ([IntPtr]$w.HWND)
    $first = $true
    foreach ($n in $Select) {
        $item = Wait-For { $w.Document.Folder.ParseName($n) } 20 "$n in the Explorer window"
        # 1 select, 4 clear the others, 8 scroll to it, 16 give it the focus
        $w.Document.SelectItem($item, $(if ($first) { 1 + 4 + 8 + 16 } else { 1 }))
        $first = $false
    }
    Start-Sleep -Milliseconds 700
    Assert (@($w.Document.SelectedItems()).Count -eq @($Select).Count) "Explorer selected $(@($w.Document.SelectedItems()).Count) of $(@($Select).Count) files"
    return $w
}

function Find-Menu([string[]]$Names, [int]$Seconds = 12) {
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    # Menu entries only, and by their exact letters: a file named
    # "compress to" in the window is not the menu's "Compress to...".
    $kinds = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::MenuItem)
    $until = (Get-Now).AddSeconds($Seconds)
    while ($true) {
        # Menus are windows of their own at the top of the desktop, or
        # live inside the Explorer window (Windows 11's own menu).
        foreach ($top in @($root.FindAll([System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition))) {
            try {
                $class = $top.Current.ClassName
                if ($class -ne '#32768' -and $class -notlike '*Popup*' -and $class -ne 'CabinetWClass' -and $class -notlike 'Xaml*' -and $class -notlike 'Microsoft.UI*') { continue }
                foreach ($e in @($top.FindAll([System.Windows.Automation.TreeScope]::Descendants, $kinds))) {
                    $n = "$($e.Current.Name)"
                    foreach ($want in $Names) { if ($n -clike $want) { return $e } }
                }
            } catch { }
        }
        if ((Get-Now) -gt $until) { return $null }
        Start-Sleep -Milliseconds 400
    }
}

function Invoke-Element($e) {
    $p = $null
    if ($e.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke(); return }
    if ($e.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$p)) { $p.Expand(); return }
    if ($e.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { $p.Select(); return }
    throw "the menu entry '$($e.Current.Name)' cannot be pressed"
}

function Open-Submenu($e) {
    $p = $null
    if ($e.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$p)) { $p.Expand() } else { Invoke-Element $e }
    Start-Sleep -Milliseconds 900
}

# Error boxes Explorer put up (the zip folder's "0x8007018B" box, for one).
# A box counts as an error only when it is there at two looks, two seconds
# apart, both times without a progress bar and without a title ending in
# "...". Windows' own "Compressing..." box has, for a moment while it
# opens, neither its title nor its bar: looked at once, it was taken for
# an error (D3 on OneDrive, 10 Dec; the picture shows the box at work).
function Get-ErrorBoxes {
    $first = @(Get-ErrorBoxesOnce)
    if (-not $first.Count) { return @() }
    Start-Sleep -Seconds 2
    $again = @(Get-ErrorBoxesOnce)
    return @($again | Where-Object { $h = $_.Handle; @($first | Where-Object { $_.Handle -eq $h }).Count -gt 0 })
}

function Get-ErrorBoxesOnce {
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $out = @()
    foreach ($top in @($root.FindAll([System.Windows.Automation.TreeScope]::Children, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, '#32770'))))) {
        try {
            $text = @($top.FindAll([System.Windows.Automation.TreeScope]::Descendants, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text))) | ForEach-Object { $_.Current.Name }) -join ' '
            # "Compressing...", "Copying...": a box with a progress bar is work going on.
            $bar = $top.FindFirst([System.Windows.Automation.TreeScope]::Descendants, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::ProgressBar)))
            if ($null -ne $bar -or "$($top.Current.Name)" -like '*...') { continue }
            $out += @{ Title = "$($top.Current.Name)"; Text = $text; Handle = [IntPtr]$top.Current.NativeWindowHandle }
        } catch { }
    }
    return $out
}

function Close-Leftovers {
    # A program a wrong press opened (Notepad, on a text file).
    foreach ($p in @(Get-Process notepad, Notepad -ErrorAction SilentlyContinue | Where-Object { $_.StartTime -gt $script:StartedAt })) { try { $p.Kill() } catch { } }
    Send-Key 'ESC'; Send-Key 'ESC'
    foreach ($p in @(Get-Process Synclone -ErrorAction SilentlyContinue | Where-Object { "$($_.MainWindowTitle)" -like 'What needs attention*' })) { try { [void]$p.CloseMainWindow() } catch { } }
    foreach ($b in @(Get-ErrorBoxes)) { [void][SyncloneDesk.Win]::PostMessage($b.Handle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
    Close-ExplorerWindows
}

function Read-ZipEntry([string]$Zip, [string]$Name) {
    $z = [System.IO.Compression.ZipFile]::OpenRead($Zip)
    try {
        $e = @($z.Entries | Where-Object { $_.Name -eq $Name })
        if (-not $e.Count) { return $null }
        $ms = New-Object IO.MemoryStream
        $s = $e[0].Open(); $s.CopyTo($ms); $s.Dispose()
        return , $ms.ToArray()
    } finally { $z.Dispose() }
}

# Works one of Explorer's two zip commands on the files and checks the zip.
function Test-Zip([string]$Folder, [string[]]$Files, [string]$Way, [string]$Id, [string]$Drive) {
    foreach ($f in $Files) { Set-CloudOnly (Join-Path $Folder $f) }
    $before = @(Get-ChildItem -LiteralPath $Folder -Filter *.zip | ForEach-Object Name)
    $want = @{}
    foreach ($f in $Files) { $want[$f] = $null }
    $w = Open-Folder $Folder $Files
    Save-Screen "$Id $Drive selected"
    if ($Way -eq 'SendTo') {
        # Shift+F10: the full menu ("Show more options").
        Send-Key 'SHIFT+F10'
        $send = Find-Menu @('Send to') 4
        if ($null -eq $send) {
            # This Windows opens its own short menu first.
            $more = Find-Menu @('Show more options') 8
            Assert ($null -ne $more) 'no menu opened on Shift+F10'
            Invoke-Element $more
            $send = Find-Menu @('Send to')
        }
        Assert ($null -ne $send) 'the menu has no "Send to" (the menu did not open, or Windows names it differently here)'
        Open-Submenu $send
        $zipIt = Find-Menu @('Compressed (zipped) folder')
        Save-Screen "$Id $Drive menu"
        Assert ($null -ne $zipIt) '"Send to" has no "Compressed (zipped) folder"'
        Invoke-Element $zipIt
    } else {
        # The Menu key: Windows 11's own menu.
        Send-Key 'APPS'
        $c = Find-Menu @('Compress to ZIP file', 'Compress to*')
        Save-Screen "$Id $Drive menu"
        if ($null -eq $c) { throw 'SKIP: this Windows has no "Compress to" in its menu' }
        if ("$($c.Current.Name)" -eq 'Compress to ZIP file') { Invoke-Element $c }
        else {
            # Asked to open by a program, this menu closes instead (seen
            # on Windows 11 build 26300): the arrow keys, as a person
            # without a mouse would.
            $at = ''
            for ($i = 0; $i -lt 40 -and $at -cnotlike 'Compress to*'; $i++) {
                Send-Key 'DOWN'
                try { $at = "$([System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name)" } catch { $at = '' }
            }
            Assert ($at -clike 'Compress to*') "the arrow keys did not reach ""Compress to"" in the menu (they stopped at '$at')"
            Send-Key 'RIGHT'
            $zipIt = Find-Menu @('ZIP File', 'ZIP file', 'ZIP*')
            Save-Screen "$Id $Drive submenu"
            Assert ($null -ne $zipIt) '"Compress to" has no "ZIP File"'
            Invoke-Element $zipIt
        }
    }
    # The zip, or an error box, whichever comes.
    $zip = $null; $box = $null
    $until = (Get-Now).AddSeconds(90)
    while (-not $zip -and -not $box -and (Get-Now) -lt $until) {
        Start-Sleep -Seconds 1
        $box = @(Get-ErrorBoxes | Where-Object { $_.Text -or $_.Title }) | Select-Object -First 1
        $new = @(Get-ChildItem -LiteralPath $Folder -Filter *.zip | Where-Object { $before -notcontains $_.Name -and $_.Length -gt 22 })
        if ($new.Count) { $zip = $new[0].FullName }
    }
    Save-Screen "$Id $Drive after"
    if ($box) { throw "Explorer showed an error: '$($box.Title)': $($box.Text)" }
    Assert ($null -ne $zip) 'no zip file appeared in 90 s, and no error either'
    # Explorer leaves the new zip's name open for typing. Escape closes
    # that; Enter would open the selected file when no name is open.
    Send-Key 'ESC'
    Start-Sleep -Seconds 3
    $late = @(Get-ErrorBoxes | Where-Object { $_.Text -or $_.Title }) | Select-Object -First 1
    if ($late) { throw "Explorer showed an error: '$($late.Title)': $($late.Text)" }
    # The zip may still be written.
    $ok = Wait-For { try { $z = [System.IO.Compression.ZipFile]::OpenRead($zip); $n = $z.Entries.Count; $z.Dispose(); $n -ge @($Files).Count } catch { $false } } 60 'the zip to hold every file'
    foreach ($f in $Files) {
        $inZip = Read-ZipEntry $zip $f
        Assert ($null -ne $inZip) "the zip does not hold $f"
        $real = [IO.File]::ReadAllBytes((Join-Path $Folder $f))
        Assert ([Convert]::ToBase64String($inZip) -eq [Convert]::ToBase64String($real)) "$f inside the zip is not the file's content ($($inZip.Length) bytes, the file has $($real.Length))"
        Assert (-not (Test-CloudOnly (Join-Path $Folder $f))) "$f is in the zip and still shows as cloud-only"
    }
    try { [void](Wait-For { @(Get-Downloads $Files[0]).Count -gt 0 } 30 'x') } catch { throw "Recent activity has no 'Downloaded' line for $($Files[0])" }
    Remove-Item -LiteralPath $zip -Force -ErrorAction SilentlyContinue
}

# --------------------------------------------------------------- checks

function Invoke-DriveChecks($D) {
    $folder = Join-Path "$($D.folder)" $script:Folder
    $name = "$($D.name)"

    Invoke-Check 'D1' $name 'Explorer''s Home downloads nothing' {
        $pic = Join-Path $folder 'home picture.png'
        # Opened once, so that it is a recent file, the kind Home lists.
        [void][IO.File]::ReadAllBytes($pic)
        [SyncloneDesk.Win]::SHAddToRecentDocs(3, $pic)
        Start-Sleep -Seconds 3
        Set-CloudOnly $pic
        $before = @(Get-Downloads 'home picture.png').Count
        foreach ($round in 1..3) {
            Close-ExplorerWindows
            Start-Process explorer.exe -ArgumentList 'shell:::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}'
            $w = Wait-For { @(Get-ExplorerWindows) | Select-Object -First 1 } 30 'an Explorer window on Home'
            Set-Foreground ([IntPtr]$w.HWND)
            if ($round -eq 3) { try { $w.Document.CurrentViewMode = 1; $w.Document.IconSize = 96 } catch { } }
            Start-Sleep -Seconds 60
            Save-Screen "D1 $name Home round $round"
            Assert (Test-CloudOnly $pic) "round ${round}: home picture.png was downloaded while Home was open"
            $now = @(Get-Downloads 'home picture.png').Count
            Assert ($now -eq $before) "round ${round}: Recent activity has a new 'Downloaded' line for home picture.png"
        }
        $listed = $false
        try { $listed = @((New-Object -ComObject Shell.Application).NameSpace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items() | Where-Object { $_.Name -like 'home picture*' }).Count -gt 0 } catch { }
        if (-not $listed) { throw 'INCONCLUSIVE: nothing was downloaded, but Home did not list home picture.png among its recent files, so it had no reason to' }
    }
    Invoke-Check 'D2' $name 'Send to > Compressed (zipped) folder on a cloud-only file' {
        Test-Zip $folder @('zip one.txt') 'SendTo' 'D2' $name
        $line = @(Get-Downloads 'zip one.txt' | Select-Object -First 1)
        $text = "$($line[0].message) $($line[0].details)"
        if ($text -notlike '*selected in a File Explorer window*') { throw "INCONCLUSIVE: the zip is right; the 'Downloaded' line does not say 'for the file selected in a File Explorer window' (it says: $($text.Trim()))" }
    }
    Invoke-Check 'D3' $name 'Send to > Compressed (zipped) folder on two files and a picture' {
        Test-Zip $folder @('zip two.txt', 'zip picture.png') 'SendTo' 'D3' $name
    }
    Invoke-Check 'D4' $name 'Windows 11''s Compress to > ZIP file on a cloud-only file' {
        Test-Zip $folder @('compress to.txt') 'CompressTo' 'D4' $name
    }
    Invoke-Check 'D5' $name 'The status icons: cloud, outlined check, solid check; a new file shows arrows, then the check' {
        $w = Open-Folder $folder @('look cloud only.txt')
        try { $w.Document.CurrentViewMode = 4 } catch { }
        Start-Sleep -Seconds 2
        Save-Screen "D5 $name details"
        foreach ($p in @(@('look cloud only.txt', 1), @('look on this device.txt', 2), @('look always kept.txt', 3))) {
            $i = Get-Icon (Join-Path $folder $p[0])
            Assert ($i -eq $p[1]) "$($p[0]) shows $(Get-IconName $i), not $(Get-IconName $p[1])"
        }
        try { $w.Document.CurrentViewMode = 1; $w.Document.IconSize = 96 } catch { }
        Start-Sleep -Seconds 2
        Save-Screen "D5 $name large icons"
        $new = Join-Path $folder "copied in $($script:Stamp).bin"
        $bytes = New-Object byte[] (3MB); (New-Object Random 7).NextBytes($bytes)
        [IO.File]::WriteAllBytes($new, $bytes)
        $seen = @{}
        $until = (Get-Now).AddSeconds(120)
        while ((Get-Now) -lt $until) {
            $i = Get-Icon $new; $seen[$i] = $true
            if ($i -eq 2 -and $seen.Count -gt 1) { break }
            if ($i -eq 2 -and ((Get-Now) -gt $until.AddSeconds(-100))) { break }
            Start-Sleep -Milliseconds 150
        }
        Save-Screen "D5 $name new file"
        Assert ((Get-Icon $new) -eq 2) "the new file ends with $(Get-IconName (Get-Icon $new)), not the outlined check"
        if (-not ($seen.ContainsKey(4) -or $seen.ContainsKey(5) -or $seen.ContainsKey(6))) { throw "INCONCLUSIVE: the new file ended with the outlined check; the sync arrows were not caught on the way (seen: $((@($seen.Keys | Sort-Object | ForEach-Object { Get-IconName $_ })) -join ', '))" }
    }
    Invoke-Check 'D6' $name '"What needs attention" with two items shows its Close button without scrolling' {
        # Two files whose names Windows cannot hold, made in the cloud.
        $tmp = Join-Path ([IO.Path]::GetTempPath()) "synclone-attn-$($script:Stamp).txt"
        [IO.File]::WriteAllText($tmp, 'a name Windows cannot hold')
        $base = "$($D.remote):$(if ("$($D.cloud_folder)".Trim('/')) { "$("$($D.cloud_folder)".Trim('/'))/" })$($script:Folder)"
        # Names Windows reserves first. OneDrive refuses those (the 10 Dec
        # round skipped D6 there); it takes names with ? and *, which rclone
        # stores as look-alike characters and gives back as ? and *, the
        # names Synclone sees and Windows cannot hold.
        $names = $null
        foreach ($pair in @(@('nul.txt', 'aux.txt'), @('what?.txt', 'star*.txt'))) {
            $made = 0
            foreach ($n in $pair) { if ((Invoke-Cloud @('copyto', $tmp, "$base/$n")) -eq 0) { $made++ } }
            if ($made -eq 2) { $names = $pair; break }
            foreach ($n in $pair) { [void](Invoke-Cloud @('deletefile', "$base/$n")) }
        }
        Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
        if (-not $names) { throw "SKIP: this cloud takes neither nul.txt and aux.txt nor what?.txt and star*.txt, so the kit has nothing here that needs attention" }
        # Whatever happens next, the two files go again: left behind, they
        # are two items needing attention in every later check (Drime's D6
        # failed for Google Drive's leftovers, 10 Dec).
        try {
        [void](Ask 'sync' @{ drive_id = $D.id } 300)
        $items = $null
        try { $items = Wait-For { $a = @((Ask 'attention' @{}).items); if ($a.Count -ge 2) { , $a } } 120 'two items in What needs attention' } catch { }
        if (-not $items) { throw "INCONCLUSIVE: the two files are in the cloud and Synclone lists $(@((Ask 'attention' @{}).items).Count) item(s) needing attention, so the window was not looked at" }
        $state = "$((Ask 'status' @{}).state)"
        Assert ($state -like '*ttention*') "with $($items.Count) items needing attention the tray says '$state'"
        Start-Process (Get-Process Synclone | Select-Object -First 1).Path -ArgumentList '--open', 'attention'
        # The window is looked at by a program of its own that can be
        # stopped: asked about its page, a window of this kind has kept
        # the asker waiting without end (seen 10 Dec).
        $look = Join-Path $script:OutDir 'look-at-window.ps1'
        $answer = Join-Path $script:OutDir 'look-at-window.json'
        [IO.File]::WriteAllText($look, @'
param([string]$Out)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$nowBase = [DateTime]::Now; $nowClock = [Diagnostics.Stopwatch]::StartNew(); function Get-Now { $nowBase + $nowClock.Elapsed }
$A = [System.Windows.Automation.AutomationElement]; $T = [System.Windows.Automation.TreeScope]; $C = [System.Windows.Automation.ControlType]
$until = (Get-Now).AddSeconds(60); $win = $null; $close = $null
while ((Get-Now) -lt $until -and -not $close) {
    try {
        $win = @($A::RootElement.FindAll($T::Children, [System.Windows.Automation.Condition]::TrueCondition) | Where-Object { "$($_.Current.Name)" -like 'What needs attention*' }) | Select-Object -First 1
        if ($win) {
            $close = $win.FindFirst($T::Descendants, (New-Object System.Windows.Automation.AndCondition(
                        (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $C::Button)),
                        (New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, 'Close')))))
        }
    } catch { }
    if (-not $close) { Start-Sleep -Seconds 1 }
}
$r = @{ window = [bool]$win; close = [bool]$close }
if ($close) {
    # What the window says at the moment it is found, and again later:
    # an empty list at first that fills is the page still asking; an
    # empty list that stays while the service lists items is a fault.
    $r.texts_at_first = @($win.FindAll($T::Descendants, (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $C::Text))) | ForEach-Object { "$($_.Current.Name)" })
    # In front of whatever else is open, so the picture taken next shows it.
    Add-Type -Namespace SyncloneLook -Name Win -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);'
    [SyncloneLook.Win]::keybd_event(0xE8, 0, 0, [UIntPtr]::Zero); [SyncloneLook.Win]::keybd_event(0xE8, 0, 2, [UIntPtr]::Zero)
    [void][SyncloneLook.Win]::SetForegroundWindow([IntPtr]$win.Current.NativeWindowHandle)
    Start-Sleep -Seconds 7   # the page asks the service every five seconds
    $w = $win.Current.BoundingRectangle; $b = $close.Current.BoundingRectangle
    $r.win = @([int]$w.Left, [int]$w.Top, [int]$w.Right, [int]$w.Bottom)
    $r.button = @([int]$b.Left, [int]$b.Top, [int]$b.Right, [int]$b.Bottom)
    $r.offscreen = [bool]$close.Current.IsOffscreen
    $r.handle = [int]$win.Current.NativeWindowHandle
    # The page puts its list in anew every five seconds: texts found just
    # before that are no longer part of the page when their words are
    # asked for, and answer with nothing (10 Dec, Google Drive: a heading
    # and four empty texts, two items of two texts each). Read again
    # until no text is empty.
    foreach ($try in 1..6) {
        $r.texts = @($win.FindAll($T::Descendants, (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $C::Text))) | ForEach-Object { "$($_.Current.Name)" })
        $r.reads = $try
        if (@($r.texts | Where-Object { -not $_ }).Count -eq 0) { break }
        Start-Sleep -Milliseconds 700
    }
}
[IO.File]::WriteAllText($Out, ($r | ConvertTo-Json -Compress -Depth 4))
'@)
        Remove-Item -LiteralPath $answer -Force -ErrorAction SilentlyContinue
        Start-Process (Get-Process Synclone | Select-Object -First 1).Path -ArgumentList '--open', 'attention'
        Start-Sleep -Seconds 3
        $p = Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$look`"", '-Out', "`"$answer`"") -WindowStyle Hidden -PassThru
        if (-not $p.WaitForExit(150000)) { try { $p.Kill() } catch { }; Save-Screen "D6 $name no answer"; throw 'INCONCLUSIVE: the window "What needs attention" did not answer a program asking where its Close button is, in 150 s; the picture of the screen shows it' }
        Save-Screen "D6 $name attention"
        Assert (Test-Path -LiteralPath $answer) 'the look at the window ended without an answer'
        $seen = Get-Content -LiteralPath $answer -Raw | ConvertFrom-Json
        Remove-Item -LiteralPath $look, $answer -Force -ErrorAction SilentlyContinue
        Assert ($seen.window) 'the window "What needs attention" did not open'
        Assert ($seen.close) 'the window has no Close button a program can find'
        $w = @($seen.win); $b = @($seen.button)
        Assert (-not $seen.offscreen -and ($b[3] - $b[1]) -gt 0 -and $b[1] -ge $w[1] -and $b[3] -le $w[3] -and $b[0] -ge $w[0] -and $b[2] -le $w[2]) "the Close button is not inside the window (button $($b -join ','); window $($w -join ','))"
        $shown = @($seen.texts)
        $listed = @((Ask 'attention' @{}).items).Count
        Assert (@($shown | Where-Object { $t = "$_"; @($names | Where-Object { $t.Contains($_) }).Count -gt 0 }).Count -ge 2) "the window does not name both files while the service lists $listed item(s). At first sight it showed: $((@($seen.texts_at_first) | Select-Object -First 8) -join ' | '); seven seconds later: $(($shown | Select-Object -First 8) -join ' | ')"
        } finally {
            foreach ($w in @(Get-Process Synclone -ErrorAction SilentlyContinue | Where-Object { "$($_.MainWindowTitle)" -like 'What needs attention*' })) { try { [void]$w.CloseMainWindow() } catch { } }
            Start-Sleep -Seconds 1
            # Away again, so the drive ends with nothing needing attention.
            foreach ($n in $names) { [void](Invoke-Cloud @('deletefile', "$base/$n")) }
            try { [void](Ask 'sync' @{ drive_id = $D.id } 300) } catch { }
        }
        [void](Wait-For { @((Ask 'attention' @{}).items).Count -eq 0 } 120 'What needs attention to be empty again')
    }
}

# Where on the screen the page in Edge shows this text (the lowest place,
# which is the file list and not the "Recents" tiles above it), or $null.
# Asked by a program of its own with a time limit: a page can keep the
# asker waiting.
function Find-OnPage([string]$Text, [int]$Seconds = 60) {
    $look = Join-Path $script:OutDir 'look-at-page.ps1'
    $answer = Join-Path $script:OutDir 'look-at-page.txt'
    if (-not (Test-Path -LiteralPath $look)) {
        [IO.File]::WriteAllText($look, @'
param([string]$Name, [string]$Out)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]; $T = [System.Windows.Automation.TreeScope]
$ids = @(Get-Process msedge -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$best = $null
foreach ($w in @($A::RootElement.FindAll($T::Children, [System.Windows.Automation.Condition]::TrueCondition))) {
    try {
        if ($ids -notcontains $w.Current.ProcessId) { continue }
        $wr = $w.Current.BoundingRectangle
        foreach ($e in @($w.FindAll($T::Descendants, (New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $Name))))) {
            $r = $e.Current.BoundingRectangle
            if ($r.Width -le 0 -or $r.Height -le 0 -or $e.Current.IsOffscreen) { continue }
            $x = [int]($r.Left + [Math]::Min($r.Width / 2, 40)); $y = [int]($r.Top + $r.Height / 2)
            if ($y -le ($wr.Top + 90) -or $y -ge ($wr.Bottom - 5)) { continue }   # not the tab strip or the address bar
            if (-not $best -or $y -gt $best[1]) { $best = @($x, $y) }
        }
    } catch { }
}
if ($best) { [IO.File]::WriteAllText($Out, "$($best[0]),$($best[1])") }
'@)
    }
    Remove-Item -LiteralPath $answer -Force -ErrorAction SilentlyContinue
    $p = Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$look`"", '-Name', "`"$Text`"", '-Out', "`"$answer`"") -WindowStyle Hidden -PassThru
    if (-not $p.WaitForExit($Seconds * 1000)) { try { $p.Kill() } catch { }; return $null }
    if (-not (Test-Path -LiteralPath $answer)) { return $null }
    $xy = @((Get-Content -LiteralPath $answer -Raw).Trim() -split ',')
    return @([int]$xy[0], [int]$xy[1])
}

function Send-Click([int]$X, [int]$Y, [switch]$Twice) {
    [void][SyncloneDesk.Win]::SetCursorPos($X, $Y)
    Start-Sleep -Milliseconds 250
    foreach ($i in 1..$(if ($Twice) { 2 } else { 1 })) {
        [SyncloneDesk.Win]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [SyncloneDesk.Win]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 120
    }
}

# Drime's website, in Edge as tester left it signed in: walks to the file
# through the website's own folders, opens it in the website's editor with
# a double click, turns the last four letters into HERE and saves with
# Ctrl+S, as a person would. (Opened by a link to the file, the editor
# says "Editing is disabled": seen 10 Dec.) Returns when the cloud holds
# the new text.
function Edit-OnDrimeWebsite($D, [string]$Name, [string]$Id) {
    $inside = @(@("$($D.cloud_folder)".Trim('/') -split '/') + @($script:Folder) | Where-Object { $_ })
    $cloud = "$($D.remote):$($inside -join '/')/$Name"
    # One window with one page, so the keys can only go to this page.
    foreach ($e in @(Get-Process msedge -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero })) { try { [void]$e.CloseMainWindow() } catch { } }
    Start-Sleep -Seconds 3
    Start-Process msedge.exe -ArgumentList '--new-window', 'https://app.drime.cloud/drive'
    $edge = Wait-For { @(Get-Process msedge -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero }) | Select-Object -First 1 } 40 'an Edge window'
    Start-Sleep -Seconds 12
    $h = $edge.MainWindowHandle
    [void][SyncloneDesk.Win]::ShowWindow($h, 3)
    # A key that means nothing, so that Windows lets this program bring
    # the window forward (Alt, the usual one, opens Edge's menu).
    [SyncloneDesk.Win]::keybd_event(0xE8, 0, 0, [UIntPtr]::Zero); [SyncloneDesk.Win]::keybd_event(0xE8, 0, 2, [UIntPtr]::Zero)
    [void][SyncloneDesk.Win]::SetForegroundWindow($h)
    Start-Sleep -Seconds 1
    foreach ($step in @($inside + @($Name))) {
        $at = $null
        foreach ($i in 1..3) { $at = Find-OnPage $step; if ($at) { break }; Start-Sleep -Seconds 5 }
        if (-not $at) { Save-Screen "$Id $($D.name) website, no $step"; Send-Key 'CTRL+W'; throw "INCONCLUSIVE: Drime's website did not show '$step' (signed out, or the page changed); the picture shows what it showed" }
        Send-Click $at[0] $at[1] -Twice
        Start-Sleep -Seconds 7
    }
    Save-Screen "$Id $($D.name) website editor"
    $r = New-Object SyncloneDesk.Win+RECT
    [void][SyncloneDesk.Win]::GetWindowRect($h, [ref]$r)
    # A click in the middle of the page puts the keyboard in the editor.
    Send-Click ([int](($r.Left + $r.Right) / 2)) ([int](($r.Top + $r.Bottom) / 2))
    Start-Sleep -Milliseconds 500
    Send-Key 'CTRL+END'
    foreach ($i in 1..4) { Send-Key 'BACK' }
    Send-Text 'HERE'
    Start-Sleep -Seconds 1
    Send-Key 'CTRL+S'
    $saved = $false
    try { [void](Wait-For { "$(Read-Cloud @('cat', $cloud))".Trim() -ceq 'cloud edit HERE' } 45 'x'); $saved = $true } catch { }
    Save-Screen "$Id $($D.name) website after"
    foreach ($b in @(Get-ErrorBoxes)) { [void][SyncloneDesk.Win]::PostMessage($b.Handle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
    Send-Key 'CTRL+W'
    if (-not $saved) {
        $inCloud = "$(Read-Cloud @('cat', $cloud))".Trim()
        throw "INCONCLUSIVE: the website's editor did not save the edit (the cloud reads '$inCloud'); the pictures show what the website did"
    }
}

# Both editor files read 'cloud edit here', here and in the cloud.
function Reset-EditorFile($D, [string]$Folder, [string]$Name) {
    $path = Join-Path $Folder $Name
    $cloud = "$($D.remote):$(if ("$($D.cloud_folder)".Trim('/')) { "$("$($D.cloud_folder)".Trim('/'))/" })$($script:Folder)/$Name"
    if (-not (Test-Path -LiteralPath $path) -or [IO.File]::ReadAllText($path) -cne 'cloud edit here') { [IO.File]::WriteAllText($path, 'cloud edit here') }
    [void](Wait-For { "$(Read-Cloud @('cat', $cloud))".Trim() -ceq 'cloud edit here' } 120 "$Name to read 'cloud edit here' in the cloud")
    Start-Sleep -Seconds 3
    return $cloud
}

function Invoke-DrimeChecks($D) {
    $folder = Join-Path "$($D.folder)" $script:Folder
    $name = "$($D.name)"
    Invoke-Check 'D9a' $name 'Drime''s website editor: a same-size edit saved there arrives, with one download and no conflict' {
        $f = 'editor same size.txt'
        [void](Reset-EditorFile $D $folder $f)
        $before = @(Get-Downloads $f).Count
        Edit-OnDrimeWebsite $D $f 'D9a'
        [void](Ask 'sync' @{ drive_id = $D.id } 300)
        [void](Wait-For { [IO.File]::ReadAllText((Join-Path $folder $f)) -ceq 'cloud edit HERE' } 120 "the website's edit to arrive in $f on this PC")
        Start-Sleep -Seconds 5
        $now = @(Get-Downloads $f).Count
        Assert (($now - $before) -eq 1) "Recent activity has $($now - $before) new 'Downloaded' lines for $f, not one"
        $c = @(Ask 'conflicts.list' @{} | Where-Object { "$($_ | ConvertTo-Json -Compress -Depth 4)" -like "*$f*" })
        Assert ($c.Count -eq 0) "a conflict is listed for $f"
        Assert (@(Get-ChildItem -LiteralPath $folder -Filter 'editor same size (conflict*').Count -eq 0) 'a conflict copy was made'
    }
    Invoke-Check 'D9b' $name 'Drime''s website editor against an edit waiting here: a conflict copy, and the website keeps its own text' {
        $f = 'editor conflict.txt'
        $cloud = Reset-EditorFile $D $folder $f
        [void](Ask 'drive.pause' @{ drive_id = $D.id })
        try {
            [IO.File]::WriteAllText((Join-Path $folder $f), 'local edit here')
            Edit-OnDrimeWebsite $D $f 'D9b'
        } finally { [void](Ask 'drive.resume' @{ drive_id = $D.id }) }
        [void](Ask 'sync' @{ drive_id = $D.id } 300)
        $copy = Wait-For { @(Get-ChildItem -LiteralPath $folder -Filter 'editor conflict (conflict*') | Select-Object -First 1 } 120 'a conflict copy beside editor conflict.txt'
        [void](Wait-For { [IO.File]::ReadAllText((Join-Path $folder $f)) -ceq 'cloud edit HERE' } 120 "$f to read the website's text")
        Assert ([IO.File]::ReadAllText($copy.FullName) -ceq 'local edit here') "the conflict copy reads '$([IO.File]::ReadAllText($copy.FullName))', not this PC's edit"
        Start-Sleep -Seconds 15
        $inCloud = "$(Read-Cloud @('cat', $cloud))".Trim()
        Assert ($inCloud -ceq 'cloud edit HERE') "the website's text was replaced: the cloud now reads '$inCloud'"
        Assert ([int](Ask 'status' @{}).conflicts -ge 1) 'the tray counts no conflict'
        $copies = @(Get-ChildItem -LiteralPath $folder -Filter 'editor conflict (conflict*').Count
        Assert ($copies -eq 1) "there are $copies conflict copies, not one"
        Remove-Item -LiteralPath $copy.FullName -Force
        [void](Wait-For { [int](Ask 'status' @{}).conflicts -eq 0 } 120 'Conflicts to go back to 0 after the copy was deleted')
        Start-Sleep -Seconds 20
        Assert (@(Get-ChildItem -LiteralPath $folder -Filter 'editor conflict (conflict*').Count -eq 0) 'the deleted conflict copy came back'
    }
}

function Invoke-MachineChecks {
    Invoke-Check 'D7' '' 'Windows Security''s protection history has nothing about Synclone' {
        $found = @()
        try { $found = @(Get-MpThreatDetection -ErrorAction Stop) } catch { throw "SKIP: this account cannot read Defender's history ($($_.Exception.Message)); the runner reads it from outside the desktop session instead" }
        $ours = @($found | Where-Object { ("$($_.Resources) $($_.ProcessName)") -match '(?i)synclone|rclone' })
        Assert ($ours.Count -eq 0) "Defender's history names Synclone or rclone $($ours.Count) time(s): $((@($ours | Select-Object -First 3 | ForEach-Object { "$($_.InitialDetectionTime) $(@($_.Resources) -join ' ')" })) -join '; ')"
    }
    Invoke-Check 'D8' '' 'The navigation pane has one Synclone entry' {
        $n = 0
        foreach ($k in @(Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace' -ErrorAction SilentlyContinue)) {
            $clsid = Split-Path $k.Name -Leaf
            $c = Get-ItemProperty "HKCU:\Software\Classes\CLSID\$clsid" -ErrorAction SilentlyContinue
            if ($c -and "$($c.'(default)')" -like 'Synclone*' -and $c.'System.IsPinnedToNameSpaceTree' -eq 1) { $n++ }
        }
        Assert ($n -eq 1) "Explorer's navigation pane has $n Synclone entries"
        Start-Process explorer.exe -ArgumentList "`"$((Ask 'status' @{}).sync_root)`""
        Start-Sleep -Seconds 4
        Save-Screen 'D8 navigation pane'
    }
}

# ------------------------------------------------------------------ run

$exit = 2
try {
    $all = @(Ask 'drive.list' @{})
    $want = if ($WholeCloud) { '' } else { '_synclone-test' }
    $mine = @($all | Where-Object { $_.state -eq 'connected' -and "$($_.cloud_folder)".Trim('/') -eq $want })
    if ($Drives) { $mine = @($mine | Where-Object { $Drives -contains $_.name }) }
    if (-not $mine.Count) { throw "no test drive found (drives: $((@($all | ForEach-Object { "$($_.name) [$($_.cloud_folder)]" })) -join ', '))" }
    $s = Ask 'status' @{}
    Say "Desktop checks, $($s.app) $($s.version) commit $($s.commit), on: $((@($mine | ForEach-Object { $_.name })) -join ', ')"
    $callsBefore = $null; try { $callsBefore = Ask 'cloud.calls' @{} } catch { }

    # The files, each with the icon its step starts from: the kit makes them.
    $prep = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $kit 'retest.ps1'), '-PrepareManual', '-Drives', ((@($mine | ForEach-Object { $_.name })) -join ','))
    if ($WholeCloud) { $prep += '-WholeCloud' }
    $prepLines = @(& powershell.exe @prep | ForEach-Object { Write-Host "    $_"; "$_" })
    if ($LASTEXITCODE -ne 0) {
        # A drive whose files could not be made fails by itself; the
        # checks go on with the others (10 Dec: OneDrive not ready stopped
        # Google Drive's and Drime's checks too).
        $ready = @()
        foreach ($d in $mine) {
            $why = @($prepLines | Where-Object { $_ -match ('^\s*(\[[0-9:]+\]\s*)?' + [regex]::Escape("$($d.name)") + ': (NOT ready|not prepared): (.*)$') } | ForEach-Object { $Matches[3] }) | Select-Object -First 1
            if ($why) { Add-Result '-' "$($d.name)" 'FAIL' 0 'The files this drive''s checks start from could not be made, so its checks did not run' "$why" }
            else { $ready += $d }
        }
        if ($ready.Count -eq $mine.Count) { throw 'retest.ps1 -PrepareManual could not make the files these checks start from' }
        $checked = $ready
    } else { $checked = $mine }

    foreach ($d in $checked) { Invoke-DriveChecks $d; if ("$($d.type)" -eq 'drime') { Invoke-DrimeChecks $d } }
    Invoke-MachineChecks
} catch {
    Add-Result '' '' 'FAIL' 0 'The desktop checks could not run' "$($_.Exception.Message)"
} finally {
    Close-Leftovers
    if (-not $KeepFiles) {
        try {
            # One drive at a time: a cloud that stopped answering must not
            # keep the others from being cleaned (OneDrive, 10 Dec).
            foreach ($d in @($mine)) {
                $rm = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $kit 'retest.ps1'), '-RemoveManual', '-Drives', "$($d.name)")
                if ($WholeCloud) { $rm += '-WholeCloud' }
                & powershell.exe @rm | ForEach-Object { Write-Host "    $_" }
            }
        } catch { Say "could not remove $($script:Folder): $($_.Exception.Message)" }
    }
    Remove-Item -LiteralPath (Join-Path $script:OutDir 'look-at-page.ps1'), (Join-Path $script:OutDir 'look-at-page.txt') -Force -ErrorAction SilentlyContinue
    $out = New-Object System.Collections.ArrayList
    $s = $null; try { $s = Ask 'status' @{} } catch { }
    [void]$out.Add("Synclone desktop checks, $((Get-Date).ToString('yyyy-MM-dd HH:mm'))")
    if ($s) { [void]$out.Add("Build: $($s.app) $($s.version), commit $($s.commit)") }
    # Requests to each cloud during these checks (D-055), Synclone's own.
    $callLines = @()
    try {
        $callsNow = Ask 'cloud.calls' @{}
        foreach ($d in @($mine)) {
            $n = "$($d.remote)"
            if (-not $callsNow.$n) { continue }
            $b = if ($callsBefore -and $callsBefore.$n -and [int64]$callsBefore.$n.calls -le [int64]$callsNow.$n.calls) { $callsBefore.$n } else { @{ calls = 0; told_to_slow_down = 0; refused = 0 } }
            $callLines += "CALLS  $n ($($d.type)): Synclone $([int64]$callsNow.$n.calls - [int64]$b.calls), told to slow down $([int64]$callsNow.$n.told_to_slow_down - [int64]$b.told_to_slow_down), refused $([int64]$callsNow.$n.refused - [int64]$b.refused)"
        }
    } catch { }
    $pass = @($script:Results | Where-Object { $_.Status -eq 'PASS' }).Count
    $fail = @($script:Results | Where-Object { $_.Status -eq 'FAIL' }).Count
    $inc = @($script:Results | Where-Object { $_.Status -eq 'INCONCLUSIVE' }).Count
    $skip = @($script:Results | Where-Object { $_.Status -eq 'SKIP' }).Count
    [void]$out.Add("RESULT: $(if ($fail) { 'FAILED' } elseif ($inc) { 'PASSED, WITH CHECKS THAT SHOWED NOTHING' } else { 'PASSED' }): $pass passed, $fail failed, $inc inconclusive, $skip skipped")
    [void]$out.Add('')
    foreach ($r in $script:Results) {
        [void]$out.Add(("{0}  {1,-3} {2,-24} {3,6:0.0}s  {4}" -f $r.Status, $(if ($r.Id) { $r.Id } else { '-' }), $(if ($r.Drive) { $r.Drive } else { '(the machine)' }), $r.Seconds, $r.Title))
        if ($r.Reason) { [void]$out.Add("      $(if ($r.Status -eq 'FAIL') { 'WHY: ' } elseif ($r.Status -eq 'INCONCLUSIVE') { 'DID NOT HAPPEN: ' } else { '' })$($r.Reason)") }
        foreach ($c in @($r.Context)) { if ($c) { [void]$out.Add("        $c") } }
    }
    if ($callLines.Count) { [void]$out.Add(''); [void]$out.Add('Requests to each cloud during these checks:'); foreach ($l in $callLines) { [void]$out.Add($l) } }
    [void]$out.Add('')
    [void]$out.Add("Pictures of the screen at each step are beside this file.")
    [IO.File]::WriteAllLines((Join-Path $script:OutDir 'report.txt'), [string[]]@($out), (New-Object Text.UTF8Encoding $true))
    foreach ($l in $out) { Write-Host $l }
    $exit = [int]($fail -gt 0)
}
exit $exit
