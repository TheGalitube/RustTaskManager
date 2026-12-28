# Compared with the Windows 11 Task Manager

✅ implemented · ➕ goes beyond Task Manager · ⚠️ limited, see note · ❌ missing

"Implemented" does not mean tested everywhere. Everything that needs administrator rights, controlling
services and signing out sessions among it, has not been tried yet. See "Not verified" in
[PROGRESS.md](../PROGRESS.md).

| Area | State | Notes |
|---|---|---|
| Processes: groups, expandable apps, totals, heat map, sorting, search | ✅ | |
| Parent–child tree, new and ended processes highlighted, sorting frozen while Ctrl is held | ➕ | |
| Disk and network per process | ⚠️ | Need administrator rights. Otherwise the *I/O* column (files, network and devices together) is shown instead. *Restart as administrator* is in the toolbar |
| GPU, GPU engine, dedicated and shared GPU memory per process | ✅ | |
| Power usage, power usage trend | ❌ | Task Manager's rating is an undocumented estimate. There is no measured value to show |
| End task, end tree, restart, switch to, priority, affinity, efficiency mode, wait chain, memory dump | ✅ | Affinity covers up to 64 logical processors |
| Run new task, optionally as administrator | ✅ | |
| Performance: CPU, memory, disks, network, GPU | ✅ | |
| One minute to one hour of history | ➕ | Limited to 3600 samples: 30 minutes at the fastest speed |
| CPU temperature | ❌ | Windows offers no reliable source without a kernel driver. Shown as N/A |
| GPU clocks, power, fan | ➕ | From the graphics driver, plus NVML for NVIDIA. Values a driver does not report are N/A |
| NPU page | ❌ | No hardware to test with |
| Compact view by double-click, copying single values | ✅ | |
| App history | ⚠️ | Own record, only while the program runs. Windows' record can be read by administrators only. Network needs administrator rights |
| Startup apps: Run keys, startup folders, Store apps | ✅ | Uses the same switch as Windows. Startup impact needs administrator rights |
| Users: usage, processes, message, disconnect, sign out | ✅ | |
| Details with 42 columns and a window per process | ➕ | |
| Services: start, stop, restart, dependencies | ✅ | Asks for administrator rights per action |
| Gaming Mode, mini monitor, alerts, favourites, CSV and JSON export, own shortcuts | ➕ | |
| Accessibility | ⚠️ | Keyboard control works. Screen readers get no content yet |

## How values are calculated

| Value | Method |
|---|---|
| CPU | Share of time all logical processors were busy. Older Windows 11 versions showed *Processor Utility* on some pages, which also weighs the clock speed and is therefore higher |
| Memory of a process | Private working set |
| GPU | Usage of the busiest engine, summed over processes, as in Task Manager |
| Disk active time | 100 % minus idle time of the physical disk |
| I/O | Bytes read and written through system calls. This includes the cache and is not the same as disk traffic |
