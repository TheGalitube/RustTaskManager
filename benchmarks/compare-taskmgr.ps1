<#
Runs RustTaskManager and the Windows Task Manager one after the other, at their default speed of one
update per second, and reads what Windows' performance counters charged each of them.
Task Manager starts with administrator rights. An ordinary script can therefore neither minimise nor
close it: its minimised usage is not measured, and you have to close its window yourself.
#>
param([Parameter(Mandatory)][string]$Exe, [int]$Settle = 8, [int]$Seconds = 15)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public static class Win {
    public delegate bool Proc(IntPtr h, IntPtr l);
    [DllImport("user32")] static extern bool EnumWindows(Proc p, IntPtr l);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32")] static extern int GetWindowTextLength(IntPtr h);
    [DllImport("user32")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    public static IntPtr Find(int id) {
        IntPtr r = IntPtr.Zero;
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
            if (p == id && IsWindowVisible(h) && GetWindowTextLength(h) > 0) { r = h; return false; } return true; }, IntPtr.Zero);
        return r;
    }
}
'@
function Get-Usage($id) { Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$id" }
function Get-Cpu($id) {
    $a = Get-Usage $id; Start-Sleep $Seconds; $b = Get-Usage $id
    [math]::Round(($b.PercentProcessorTime - $a.PercentProcessorTime) / ($b.Timestamp_Sys100NS - $a.Timestamp_Sys100NS) / [Environment]::ProcessorCount * 100, 3)
}
function Get-Row($name, $id) {
    $cpu = Get-Cpu $id; $u = Get-Usage $id
    [ordered]@{ Program = $name; CpuVisible = $cpu; PrivateMB = [math]::Round($u.PrivateBytes / 1MB, 1)
        PrivateWorkingSetMB = [math]::Round($u.WorkingSetPrivate / 1MB, 1); Handles = $u.HandleCount; Threads = $u.ThreadCount }
}
if (Get-Process Taskmgr, RustTaskManager -ErrorAction SilentlyContinue) { throw 'Close Task Manager and RustTaskManager first.' }
$load = (Get-Counter '\Processor Information(_Total)\% Processor Time' -SampleInterval 3).CounterSamples[0].CookedValue
'Load of the computer before the run: {0:n0} %, {1} processes' -f $load, (Get-Process).Count

$p = Start-Process $Exe -PassThru
Start-Sleep $Settle
$row = Get-Row 'RustTaskManager' $p.Id
$h = [Win]::Find($p.Id)
[void][Win]::ShowWindow($h, 6); Start-Sleep 2
$row.CpuMinimized = Get-Cpu $p.Id
[void][Win]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
if (-not $p.WaitForExit(5000)) { $p.Kill() }
[pscustomobject]$row | Format-List

Start-Process "$env:SystemRoot\System32\Taskmgr.exe"
Start-Sleep $Settle
[pscustomobject](Get-Row 'Task Manager' (Get-Process Taskmgr | Select-Object -First 1).Id) | Format-List
'Please close the Task Manager window.'
