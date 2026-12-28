<# Time from starting the process until its window is visible, seen from outside. Warm starts. #>
param([Parameter(Mandatory)][string]$Exe, [int]$Runs = 10)
Add-Type @'
using System; using System.Diagnostics; using System.Runtime.InteropServices; using System.Threading;
public static class Startup {
    delegate bool Proc(IntPtr h, IntPtr l);
    [DllImport("user32")] static extern bool EnumWindows(Proc p, IntPtr l);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32")] static extern int GetWindowTextLength(IntPtr h);
    [DllImport("user32")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("dwmapi")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int size);
    static IntPtr Find(int id) {
        IntPtr r = IntPtr.Zero;
        EnumWindows((h, l) => { uint p; int cloaked; GetWindowThreadProcessId(h, out p);
            if (p != id || !IsWindowVisible(h) || GetWindowTextLength(h) == 0) return true;
            DwmGetWindowAttribute(h, 14, out cloaked, 4);
            if (cloaked != 0) return true;
            r = h; return false; }, IntPtr.Zero);
        return r;
    }
    public static double Once(string exe) {
        var info = new ProcessStartInfo(exe) { UseShellExecute = false };
        var w = Stopwatch.StartNew();
        using (var p = Process.Start(info)) {
            IntPtr h;
            while ((h = Find(p.Id)) == IntPtr.Zero) {
                if (p.HasExited || w.ElapsedMilliseconds > 15000) throw new Exception("no window");
                Thread.Sleep(1);
            }
            double ms = w.Elapsed.TotalMilliseconds;
            Thread.Sleep(1500);
            PostMessage(h, 0x10, IntPtr.Zero, IntPtr.Zero);
            if (!p.WaitForExit(5000)) p.Kill();
            return ms;
        }
    }
}
'@
$ms = 1..$Runs | ForEach-Object { [Startup]::Once((Resolve-Path $Exe).Path) } | Sort-Object
'median {0:n0} ms, from {1:n0} to {2:n0} ms, {3} runs' -f $ms[[int][math]::Floor(($ms.Count - 1) / 2)], $ms[0], $ms[-1], $ms.Count
