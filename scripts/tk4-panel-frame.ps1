# Prueba TK #4: panel sin decoraciones nativas.
# Comprueba: cabecera unica (captura), arrastre por la cabecera web,
# redimensionado por el borde inferior-derecho, ocultar con el boton x y
# reabrir con Ctrl+Mayus+Espacio. Informe JSON por stdout.
#
# Todas las coordenadas de cursor son pixeles fisicos de pantalla: el arrastre
# mueve la ventana 1:1 con el cursor, sin depender de la DPI. El boton x se
# busca por barrido desde el borde derecho (el scrollbar de la pagina corre el
# control hacia adentro y su posicion exacta depende del contenido).
param(
    [string] $Exe = 'target\debug\boetos.exe',
    [string] $Evidence = 'Docs\assets\evidencia\fase-0'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'native-win.ps1')
Add-Type -AssemblyName System.Windows.Forms

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class Tk4Native {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, uint data, UIntPtr extra);
    public const uint LEFTDOWN = 0x0002, LEFTUP = 0x0004;
}
"@
[Tk4Native]::SetProcessDPIAware() | Out-Null

function Get-Rect([IntPtr] $Handle) {
    $r = New-Object Tk4Native+RECT
    [void][Tk4Native]::GetWindowRect($Handle, [ref] $r)
    return $r
}
function Invoke-Drag([int] $FromX, [int] $FromY, [int] $DeltaX, [int] $DeltaY, [int] $Steps = 24) {
    [void][Tk4Native]::SetCursorPos($FromX, $FromY)
    Start-Sleep -Milliseconds 120
    [Tk4Native]::mouse_event([Tk4Native]::LEFTDOWN, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 120
    for ($i = 1; $i -le $Steps; $i++) {
        [void][Tk4Native]::SetCursorPos($FromX + [int]($DeltaX * $i / $Steps), $FromY + [int]($DeltaY * $i / $Steps))
        Start-Sleep -Milliseconds 12
    }
    Start-Sleep -Milliseconds 120
    [Tk4Native]::mouse_event([Tk4Native]::LEFTUP, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 400
}
function Invoke-Click([int] $X, [int] $Y) {
    [void][Tk4Native]::SetCursorPos($X, $Y)
    Start-Sleep -Milliseconds 120
    [Tk4Native]::mouse_event([Tk4Native]::LEFTDOWN, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
    [Tk4Native]::mouse_event([Tk4Native]::LEFTUP, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 500
}
function Wait-Panel($Process, [bool] $Visible, [int] $TimeoutSec) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    while ($watch.Elapsed.TotalSeconds -lt $TimeoutSec) {
        if ($Process.HasExited) { throw "Boetos termino con codigo $($Process.ExitCode)." }
        $panel = Find-PanelWindow (Get-AppWindows $Process.Id)
        if (($null -ne $panel) -and $panel.Visible -eq $Visible) { return $panel }
        Start-Sleep -Milliseconds 150
    }
    return $null
}

$report = [ordered]@{}
$process = $null
try {
    $stdout = Join-Path $env:TEMP 'opencode\boetos-tk4-stdout.log'
    $stderr = Join-Path $env:TEMP 'opencode\boetos-tk4-stderr.log'
    $process = Start-Boetos $Exe $stdout $stderr
    if ($null -eq (Wait-Panel $process $false 45)) { throw 'El panel no se creo durante el arranque.' }

    # Abrir por atajo: reintentar mientras la app termina de asentarse.
    $panel = $null
    for ($attempt = 1; $attempt -le 5 -and $null -eq $panel; $attempt++) {
        Start-Sleep -Milliseconds 1500
        [BoetosNative.Native]::CtrlShiftSpace()
        $panel = Wait-Panel $process $true 4
    }
    if ($null -eq $panel) { throw 'El atajo no abrio el panel.' }
    Start-Sleep -Milliseconds 1200

    # Captura de evidencia: una sola cabecera.
    New-Item -ItemType Directory -Force -Path $Evidence | Out-Null
    $capture = Join-Path $Evidence '2026-12-18-windows-tk4-panel-sin-marco.png'
    $bitmap = New-WindowBitmap $panel
    try { $bitmap.Save($capture, [System.Drawing.Imaging.ImageFormat]::Png) } finally { $bitmap.Dispose() }
    $report.capture = $capture

    # 1. Arrastrar la cabecera: +180 x +120 pixeles fisicos del cursor.
    #    La inyeccion a veces no engancha el bucle modal de movimiento: reintentar.
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $dragOk = $false
    $r1 = Get-Rect $panel.Handle
    for ($try = 1; $try -le 3 -and -not $dragOk; $try++) {
        $r0 = Get-Rect $panel.Handle
        Invoke-Drag ($r0.Left + [int] (($r0.Right - $r0.Left) * 0.30)) ($r0.Top + 38) 180 120
        $panel = Find-PanelWindow (Get-AppWindows $process.Id)
        $r1 = Get-Rect $panel.Handle
        $dx = $r1.Left - $r0.Left; $dy = $r1.Top - $r0.Top
        $dragOk = ([Math]::Abs($dx - 180) -le 8) -and ([Math]::Abs($dy - 120) -le 8)
        $report."drag_try_$try" = "($dx,$dy)"
    }
    $report.drag_moved = $dragOk

    # 2. Reubicar la ventana para que el rincon inferior-derecho quede dentro de
    #    la pantalla (un clic fuera no llega al panel: cae en la barra de tareas).
    $margin = 200
    $shiftX = [Math]::Min(0, $screen.Width - $margin - $r1.Right)
    $shiftY = [Math]::Min(0, $screen.Height - $margin - $r1.Bottom)
    if ($shiftX -lt 0 -or $shiftY -lt 0) {
        $headerX = $r1.Left + [int] (($r1.Right - $r1.Left) * 0.30)
        Invoke-Drag $headerX ($r1.Top + 38) $shiftX $shiftY
        $panel = Find-PanelWindow (Get-AppWindows $process.Id)
        $r1 = Get-Rect $panel.Handle
    }
    $report.recenter_shift = "($shiftX,$shiftY)"

    # 3. Redimensionar desde el rincón inferior-derecho: +100 x +80 pixeles fisicos.
    $w0 = $r1.Right - $r1.Left; $h0 = $r1.Bottom - $r1.Top
    Invoke-Drag ($r1.Right - 4) ($r1.Bottom - 4) 100 80
    $panel = Find-PanelWindow (Get-AppWindows $process.Id)
    $r2 = Get-Rect $panel.Handle
    $report.resize_delta_w = ($r2.Right - $r2.Left) - $w0
    $report.resize_delta_h = ($r2.Bottom - $r2.Top) - $h0
    $report.resize_ok = ([Math]::Abs($report.resize_delta_w - 100) -le 8) -and
                        ([Math]::Abs($report.resize_delta_h - 80) -le 8)

    # 4. Ocultar con el boton x: barrido desde el borde derecho (pixeles fisicos).
    $hidden = $false
    $hiddenAt = $null
    foreach ($offset in 55, 70, 85, 100, 115, 130) {
        if (-not $panel.Visible) { break }
        Invoke-Click ($r2.Right - $offset) ($r2.Top + 38)
        $panel = Find-PanelWindow (Get-AppWindows $process.Id)
        if (($null -ne $panel) -and (-not $panel.Visible)) { $hidden = $true; $hiddenAt = $offset }
    }
    $report.hide_button_worked = $hidden
    $report.hide_click_offset_px = $hiddenAt

    # 5. Reabrir por atajo.
    [BoetosNative.Native]::CtrlShiftSpace()
    $reopened = Wait-Panel $process $true 10
    $report.reopened_with_shortcut = ($null -ne $reopened)
    if ($null -ne $reopened) {
        $r3 = Get-Rect $reopened.Handle
        $report.position_preserved = ([Math]::Abs($r3.Left - $r2.Left) -le 8) -and ([Math]::Abs($r3.Top - $r2.Top) -le 8)
        $report.size_preserved = ([Math]::Abs(($r3.Right - $r3.Left) - ($r2.Right - $r2.Left)) -le 8) -and
                                 ([Math]::Abs(($r3.Bottom - $r3.Top) - ($r2.Bottom - $r2.Top)) -le 8)
    }
}
finally {
    Stop-Boetos $process
}
$report | ConvertTo-Json -Depth 4
