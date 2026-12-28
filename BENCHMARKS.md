# Benchmarks

Measured on 28 December 2026 with version 0.1.0 (release profile). One computer, one run per table
unless stated. Other programs were running and kept the processor about 28 % busy, so treat small
differences as noise. Repeat the measurements with the scripts below.

**Computer:** Ryzen 7 5800X (8 cores, 16 threads), RTX 5070, 64 GB DDR4-3600, Windows 11 Pro build
26200, about 650 processes. The Windows 10 reference system from the project goals was not available.

CPU values are shares of the whole processor (100 % = all 16 threads).

## Goals

| Goal | Target | Measured | |
|---|---|---|---|
| CPU, window visible | < 0.5 % | 0.15 % | ✅ |
| CPU, minimised | < 0.1 % | 0.007 % | ✅ |
| Private memory | < 50 MB | 23 MB | ✅ |
| First frame drawn | < 200 ms | 107 ms | ✅ |
| First process list drawn | < 200 ms | 131 ms | ✅ |
| Frame with 1000 processes | smooth | 1.5 ms while scrolling | ✅ |

Start-up is the median of ten warm starts (first frame 98–213 ms, list 115–226 ms), counted from the
beginning of `main`. Loading the program before that is not included. A cold start after booting was
not measured.

## Against the Windows Task Manager

Same computer, one after the other, over 14 seconds each. RustTaskManager showed the Processes page and
updated once per second. Page and speed of Task Manager were whatever the user had set and were not
checked. The figures come from an earlier version of `benchmarks/compare-taskmgr.ps1` and a separate
reading of the same counters, because Task Manager restarts itself with administrator rights.

| | RustTaskManager | Task Manager |
|---|---|---|
| CPU, visible | 0.15 % | 1.75 % |
| Private memory | 23.0 MB | 167.7 MB |
| Private working set | 19.7 MB | 119.4 MB |
| Handles | 424 | 1233 |
| Threads | 10 | 45 |

The comparison is not entirely even: Task Manager ran with administrator rights and showed disk and
network usage per process, RustTaskManager ran without and showed I/O instead. Task Manager's
minimised usage could not be measured, because Windows does not let an ordinary script minimise it.

## Drawing

`--bench-frames`, window 1120 × 760 at 100 %, mean of 150 frames while scrolling, and of 40 frames that
had to group and sort new data. The rows are copies of the real processes.

| Processes in the list | Scrolling | New data |
|---|---|---|
| Processes page, 1000 | 1.48 ms | 2.07 ms |
| Processes page, 2000 | 1.65 ms | 2.90 ms |
| Details page, 1000 | 2.01 ms | 1.95 ms |
| Details page, 2000 | 1.61 ms | 2.32 ms |

## Collecting

`--bench 15`, 655 processes, on a background thread.

| | Median | 95th percentile |
|---|---|---|
| Complete sample | 20.3 ms | 39.3 ms |
| – processes | 13.8 ms | 28.1 ms |
| – GPU and sensors | 2.8 ms | 8.7 ms |
| – memory, CPU, network, disk | 1.3 ms | – |
| Grouping | 0.3 ms | 0.5 ms |

## Over time

LONGRUN

## Accuracy

`benchmarks/compare-counters.ps1` against Windows' counters over about the same five seconds:
committed memory 52,793 / 52,776 MB, paged pool 1,878 / 1,877 MB, non-paged pool 1,866 / 1,866 MB,
GPU 3D 14.8 / 14.2 %, video decode 4.6 / 4.6 %, video encode 2.9 / 2.9 %. The private working set was
within 1 MB for 639 of 650 processes, the largest difference was 41 MB.

Two values differed clearly in that run: total CPU 29.3 / 18.7 % and writes to disk 1 4.1 / 2.7 MB/s. The two
programs did not measure exactly the same seconds, and starting them caused load itself. Total CPU is
therefore compared with `GetSystemTimes` over exactly the same
interval in `tests/sampling.rs`: 23.03 / 22.95 %, 18.85 / 18.60 %, 20.83 / 20.85 %.

## Why there is no eframe

The interface uses egui, but not its usual window layer eframe. An empty window was measured first:

| Empty window | First frame | Private memory | Handles |
|---|---|---|---|
| eframe with OpenGL | 1.0–1.5 s | 88 MB | 477 |
| eframe with wgpu | 5.9 s | 424 MB | 805 |
| own software renderer (this program with all data) | 0.1 s | 23 MB | 424 |

Loading a graphics driver costs more than drawing this interface on the processor. Our renderer draws
only when something changed. It does no GPU work of its own; Windows still composes the window.

## Not measured

Windows 10, cold start, several GPUs, memory pressure, windows on several monitors with different
scaling, and the cost with administrator rights (network tracing).
