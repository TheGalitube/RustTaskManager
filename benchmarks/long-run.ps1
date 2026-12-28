<# Keeps the program open and prints memory and handles once a minute. #>
param([Parameter(Mandatory)][string]$Exe, [int]$Minutes = 8, [string]$Arguments = '--page performance')
$p = Start-Process $Exe -ArgumentList $Arguments -PassThru
Start-Sleep 20
for ($i = 0; $i -le $Minutes; $i++) {
    if ($p.HasExited) { "exited with code $($p.ExitCode)"; break }
    $p.Refresh()
    '{0,3} min  private {1:n1} MB  handles {2}  threads {3}  CPU time {4:n1} s' -f $i, ($p.PrivateMemorySize64 / 1MB), $p.HandleCount, $p.Threads.Count, $p.TotalProcessorTime.TotalSeconds
    if ($i -lt $Minutes) { Start-Sleep 60 }
}
if (-not $p.HasExited) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(5000)) { 'had to be ended'; $p.Kill() } }
