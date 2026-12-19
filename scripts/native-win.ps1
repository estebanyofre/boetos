# Funciones nativas compartidas por las pruebas de escritorio de Boetos en Windows.
# No se ejecuta solo: los otros scripts lo cargan con `. (Join-Path $PSScriptRoot 'native-win.ps1')`.

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
if (-not ('BoetosNative' -as [type])) {
    Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace BoetosNative
{
    public sealed class WindowInfo
    {
        public long Handle;
        public string Title;
        public bool Visible;
        public int Width, Height, ClientWidth, ClientHeight;
    }

    public static class Native
    {
        [StructLayout(LayoutKind.Sequential)]
        public struct RECT { public int Left, Top, Right, Bottom; }
        [StructLayout(LayoutKind.Sequential)]
        public struct POINT { public int X, Y; }
        [StructLayout(LayoutKind.Sequential)]
        public struct MEMORY_COUNTERS
        {
            public uint cb, PageFaultCount;
            public UIntPtr PeakWorkingSetSize, WorkingSetSize, QuotaPeakPagedPoolUsage, QuotaPagedPoolUsage,
                QuotaPeakNonPagedPoolUsage, QuotaNonPagedPoolUsage, PagefileUsage, PeakPagefileUsage,
                PrivateUsage, PrivateWorkingSetSize, SharedCommitUsage;
        }
        private delegate bool EnumProc(IntPtr h, IntPtr l);

        [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc p, IntPtr l);
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
        [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr h);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowText(IntPtr h, StringBuilder title, int capacity);
        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr h, out RECT r);
        [DllImport("user32.dll")] private static extern bool GetClientRect(IntPtr h, out RECT r);
        [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
        [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
        [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
        [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
        [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
        [DllImport("user32.dll")] private static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
        [DllImport("user32.dll")] private static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
        [DllImport("kernel32.dll")] private static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
        [DllImport("kernel32.dll")] private static extern bool CloseHandle(IntPtr h);
        [DllImport("psapi.dll")] private static extern bool GetProcessMemoryInfo(IntPtr process, ref MEMORY_COUNTERS counters, uint cb);

        // Todas las ventanas de nivel superior del proceso, visibles o no.
        public static List<WindowInfo> WindowsOf(uint pid)
        {
            var list = new List<WindowInfo>();
            EnumWindows((h, l) =>
            {
                uint owner;
                GetWindowThreadProcessId(h, out owner);
                if (owner != pid) return true;
                RECT outer, client;
                GetWindowRect(h, out outer);
                GetClientRect(h, out client);
                var title = new StringBuilder(256);
                GetWindowText(h, title, title.Capacity);
                list.Add(new WindowInfo
                {
                    Handle = h.ToInt64(),
                    Title = title.ToString(),
                    Visible = IsWindowVisible(h),
                    Width = outer.Right - outer.Left, Height = outer.Bottom - outer.Top,
                    ClientWidth = client.Right, ClientHeight = client.Bottom,
                });
                return true;
            }, IntPtr.Zero);
            return list;
        }

        // 2 = PW_RENDERFULLCONTENT: incluye el contenido del WebView.
        public static void Print(long handle, IntPtr hdc) { PrintWindow(new IntPtr(handle), hdc, 2); }

        public static long Foreground() { return GetForegroundWindow().ToInt64(); }

        public static void CtrlShiftSpace()
        {
            const uint DOWN = 0, UP = 2;
            keybd_event(0x11, 0, DOWN, UIntPtr.Zero);
            keybd_event(0x10, 0, DOWN, UIntPtr.Zero);
            keybd_event(0x20, 0, DOWN, UIntPtr.Zero);
            keybd_event(0x20, 0, UP, UIntPtr.Zero);
            keybd_event(0x10, 0, UP, UIntPtr.Zero);
            keybd_event(0x11, 0, UP, UIntPtr.Zero);
        }

        // Un clic izquierdo en una posición relativa al área cliente (0..1).
        public static void ClickClient(long handle, int clientWidth, int clientHeight, double fx, double fy)
        {
            POINT origin = new POINT();
            ClientToScreen(new IntPtr(handle), ref origin);
            POINT saved;
            GetCursorPos(out saved);
            SetCursorPos(origin.X + (int)(clientWidth * fx), origin.Y + (int)(clientHeight * fy));
            const uint LEFTDOWN = 2, LEFTUP = 4;
            mouse_event(LEFTDOWN, 0, 0, 0, UIntPtr.Zero);
            mouse_event(LEFTUP, 0, 0, 0, UIntPtr.Zero);
            SetCursorPos(saved.X, saved.Y);
        }

        // Working set privado en bytes (la columna «Memoria privada en trabajo»
        // del Administrador de tareas); devuelve 0 si no se pudo consultar.
        public static ulong PrivateWorkingSet(uint pid)
        {
            // 0x1000 = PROCESS_QUERY_LIMITED_INFORMATION
            IntPtr process = OpenProcess(0x1000, false, pid);
            if (process == IntPtr.Zero) return 0;
            try
            {
                MEMORY_COUNTERS counters = new MEMORY_COUNTERS();
                int size = Marshal.SizeOf(typeof(MEMORY_COUNTERS));
                counters.cb = (uint)size;
                if (!GetProcessMemoryInfo(process, ref counters, (uint)size)) return 0;
                return counters.PrivateWorkingSetSize.ToUInt64();
            }
            finally { CloseHandle(process); }
        }
    }
}
'@
}

function Get-AppWindows([int] $ProcessId) {
    # La coma evita que PowerShell desembole la lista al devolverla.
    return ,([BoetosNative.Native]::WindowsOf([uint32] $ProcessId))
}

function Find-AvatarWindow($Windows, [int] $AvatarSize = 128) {
    # Win32 puede devolver un área cliente unos píxeles más ancha por el marco y el DPI.
    foreach ($window in $Windows) {
        if ([Math]::Abs($window.ClientWidth - $AvatarSize) -le 8 -and
            [Math]::Abs($window.ClientHeight - $AvatarSize) -le 8) { return $window }
    }
    return $null
}

# Identifica el panel incluso oculto o redimensionado, excluyendo las ventanas
# auxiliares de WebView2. Devuelve $null mientras el panel diferido no exista.
function Find-PanelWindow($Windows) {
    # La pantalla de bienvenida (448x328) también se titula «Boetos»: no es el panel.
    return ($Windows | Where-Object { $_.Title -ceq 'Boetos' -and -not ([Math]::Abs($_.ClientWidth - 448) -le 8 -and [Math]::Abs($_.ClientHeight - 328) -le 8) } | Select-Object -First 1)
}

function New-WindowBitmap($window) {
    # Las medidas llegan en unidades lógicas; PrintWindow pinta en píxeles físicos.
    $scale = [BoetosNative.Native]::GetDpiForWindow([IntPtr] $window.Handle) / 96.0
    $bitmap = New-Object System.Drawing.Bitmap ([int] ($window.ClientWidth * $scale)), ([int] ($window.ClientHeight * $scale))
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        $hdc = $graphics.GetHdc()
        try { [BoetosNative.Native]::Print($window.Handle, $hdc) }
        finally { $graphics.ReleaseHdc($hdc) }
    }
    finally { $graphics.Dispose() }
    return $bitmap
}

function Measure-ChangedPixels($Before, $After) {
    # Muestrea una de cada 16 píxeles: alcanza para notar si apareció texto.
    $changed = 0
    for ($y = 0; $y -lt $Before.Height; $y += 4) {
        for ($x = 0; $x -lt $Before.Width; $x += 4) {
            if ($Before.GetPixel($x, $y).ToArgb() -ne $After.GetPixel($x, $y).ToArgb()) { $changed++ }
        }
    }
    return $changed
}

function Start-Boetos([string] $Exe, [string] $StdoutPath, [string] $StderrPath) {
    if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) { throw "No existe $Exe." }
    if (@(Get-Process -Name 'boetos' -ErrorAction SilentlyContinue).Count -gt 0) {
        throw 'Hay una instancia de Boetos abierta. El shell es de instancia única: cerrala antes de probar.'
    }
    $exePath = (Resolve-Path -LiteralPath $Exe).Path
    return (Start-Process -FilePath $exePath -PassThru -RedirectStandardOutput $StdoutPath -RedirectStandardError $StderrPath)
}

function Stop-Boetos($Process) {
    if ($null -ne $Process -and -not $Process.HasExited) {
        $Process.Kill()
        [void] $Process.WaitForExit(5000)
    }
}

# Espera a que la app esté lista: el avatar visible y la ventana del panel
# creada (oculta o bajo demanda), según lo que se pida. Devuelve los milisegundos
# transcurridos, o lanza si la app termina o no queda lista a tiempo.
function Wait-BoetosReady($Process, [int] $TimeoutSec, [System.Diagnostics.Stopwatch] $Watch, [int] $AvatarSize = 128, [bool] $RequireAvatar = $true, [bool] $RequirePanel = $true) {
    while ($Watch.Elapsed.TotalSeconds -lt $TimeoutSec) {
        if ($Process.HasExited) { throw "Boetos terminó durante el arranque con código $($Process.ExitCode)." }
        $windows = Get-AppWindows $Process.Id
        $avatar = Find-AvatarWindow $windows $AvatarSize
        $panel = Find-PanelWindow $windows
        $avatarReady = (($null -ne $avatar) -and $avatar.Visible) -or -not $RequireAvatar
        $panelReady = ($null -ne $panel) -or -not $RequirePanel
        if ($avatarReady -and $panelReady -and ($Watch.ElapsedMilliseconds -gt 1500)) {
            return [int] $Watch.ElapsedMilliseconds
        }
        Start-Sleep -Milliseconds 250
    }
    throw "Boetos no quedó listo en $TimeoutSec s."
}
