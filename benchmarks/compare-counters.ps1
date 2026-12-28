<#
Compares one RustTaskManager export with Windows' own performance counters for the same
seconds. Counter paths are English; on other languages Get-Counter needs translated names.
#>
param([Parameter(Mandatory)][string]$Exe)
$file = Join-Path $env:TEMP "rtm-compare-$PID.json"
$paths = '\Processor Information(_Total)\% Processor Time', '\Memory\Available Bytes', '\Memory\Committed Bytes',
    '\Memory\Pool Paged Bytes', '\Memory\Pool Nonpaged Bytes', '\System\Processes', '\System\Threads',
    '\PhysicalDisk(*)\% Idle Time', '\PhysicalDisk(*)\Disk Write Bytes/sec', '\GPU Engine(*)\Utilization Percentage'
$p = Start-Process $Exe -ArgumentList '--export', "`"$file`"" -PassThru
Start-Sleep -Milliseconds 2100
$set = (Get-Counter $paths -SampleInterval 5 -MaxSamples 1).CounterSamples
$p.WaitForExit()
$private = @{}
Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property IDProcess, WorkingSetPrivate | ForEach-Object { $private[[int]$_.IDProcess] = [double]$_.WorkingSetPrivate }
$j = Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json
Remove-Item $file
$j | Select-Object -ExcludeProperty processes * | ConvertTo-Json -Depth 6
'--- Windows counters'
$set | Where-Object { $_.Path -notmatch 'gpu engine' } | ForEach-Object { '{0} = {1:n2}' -f ($_.Path -replace '^\\\\[^\\]+', ''), $_.CookedValue }
$set | Where-Object { $_.Path -match 'gpu engine' } | Group-Object { $_.InstanceName -replace '^pid_\d+_', '' } |
    ForEach-Object { [pscustomobject]@{ Engine = $_.Name; Sum = ($_.Group | Measure-Object CookedValue -Sum).Sum } } |
    Where-Object Sum -gt 0.5 | Sort-Object Sum -Descending | ForEach-Object { '{0} = {1:n2}' -f $_.Engine, $_.Sum }
'--- private working set, all processes in both lists'
$d = foreach ($x in $j.processes) { if ($private.ContainsKey([int]$x.pid) -and $x.pid) { [math]::Abs($private[[int]$x.pid] - $x.private_working_set_bytes) / 1MB } }
$m = $d | Measure-Object -Average -Maximum
'{0} processes, mean difference {1:n3} MB, largest {2:n1} MB, equal within 1 MB: {3}' -f $m.Count, $m.Average, $m.Maximum, @($d | Where-Object { $_ -lt 1 }).Count
