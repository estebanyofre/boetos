# Prueba nativa minima de Boetos en Windows.
#
# Lanza la app compilada con `--features custom-protocol`, espera a que esten
# listos el avatar y el panel, verifica que el arranque no robe el foco, abre el
# panel con el atajo, comprueba que recibe el foco, escribe un texto y guarda una
# captura de cada ventana visible de la app (solo el contenido de esas ventanas,
# no el escritorio). Cierra el proceso al terminar. El informe sale como JSON.
#
# Uso: scripts/native-smoke.ps1 [-Exe <ruta>] [-OutDir <directorio>] [-ValidateOnly]
# Requiere un escritorio con sesion iniciada. No sustituye el checklist manual de
# Docs/LOCAL_GRAPHICAL_TESTING.md: cubre el arranque, el foco y la apertura del panel.

param(
    [string] $Exe = 'target\debug\boetos.exe',
    [string] $OutDir = (Join-Path $env:LOCALAPPDATA 'Temp\opencode\boetos-native-smoke'),
    [int] $StartupTimeoutSec = 45,
    [int] $PanelTimeoutSec = 10,
    [string] $TypedText = 'hola',
    [int] $AvatarSize = 128,
    # Posición del primer campo de texto, como fracción del área cliente del panel.
    [double] $FieldX = 0.30,
    [double] $FieldY = 0.72,
    [switch] $ValidateOnly
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'native-win.ps1')

if ($ValidateOnly) { 'native-smoke: sintaxis y codigo nativo correctos'; return }

function Save-VisibleWindows([System.Collections.Generic.List[BoetosNative.WindowInfo]] $Windows, [string] $Prefix) {
    $paths = @()
    foreach ($window in $Windows) {
        if (-not $window.Visible -or $window.ClientWidth -lt 100 -or $window.ClientHeight -lt 100) { continue }
        $path = Join-Path $OutDir ('{0}-{1}.png' -f $Prefix, $window.Handle)
        $bitmap = New-WindowBitmap $window
        try { $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png) }
        finally { $bitmap.Dispose() }
        $paths += $path
    }
    return ,$paths
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$stdout = Join-Path $OutDir 'stdout.log'
$stderr = Join-Path $OutDir 'stderr.log'
foreach ($path in $stdout, $stderr) {
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
}

$watch = [System.Diagnostics.Stopwatch]::StartNew()
$report = [ordered]@{
    ready = $null
    avatar_visible = $false
    panel_precreated = $false
    app_took_focus_during_startup = $false
    panel_opened = $false
    panel_focused = $false
    typed_text_changed_panel = $null
    windows_at_ready = @()
    timeline = @()
}
$process = $null
$expectPrecreatedPanel = $env:BOETOS_LAZY_PANEL -ne '1'
try {
    $process = Start-Boetos $Exe $stdout $stderr

    # 1. Arranque: esperar el avatar visible y el panel (creado oculto o bajo demanda).
    $seen = @{}
    while ($watch.Elapsed.TotalSeconds -lt $StartupTimeoutSec) {
        if ($process.HasExited) { throw "Boetos terminó durante el arranque con código $($process.ExitCode). Mirá stderr.log." }
        $windows = Get-AppWindows $process.Id
        foreach ($window in $windows) {
            $key = '{0}:{1}' -f $window.Handle, $window.Visible
            if (-not $seen.ContainsKey($key)) {
                $seen[$key] = $true
                $report.timeline += [ordered]@{ ms = [int] $watch.ElapsedMilliseconds; handle = $window.Handle; visible = $window.Visible; client_width = $window.ClientWidth; client_height = $window.ClientHeight }
            }
        }
        $avatar = Find-AvatarWindow $windows $AvatarSize
        $panel = Find-PanelWindow $windows
        if (@($windows | ForEach-Object { $_.Handle }) -contains [BoetosNative.Native]::Foreground()) {
            $report.app_took_focus_during_startup = $true
        }
        $panelReady = ($null -ne $panel) -or -not $expectPrecreatedPanel
        if (($null -ne $avatar) -and $avatar.Visible -and $panelReady -and ($watch.ElapsedMilliseconds -gt 1500)) { break }
        Start-Sleep -Milliseconds 250
    }
    $report.ready = [int] $watch.ElapsedMilliseconds
    $report.avatar_visible = ($null -ne $avatar) -and $avatar.Visible
    $report.panel_precreated = ($null -ne $panel)
    foreach ($window in (Get-AppWindows $process.Id)) {
        $report.windows_at_ready += [ordered]@{ visible = $window.Visible; client_width = $window.ClientWidth; client_height = $window.ClientHeight }
    }
    $report.screenshots_startup = Save-VisibleWindows (Get-AppWindows $process.Id) 'startup'

    # 2. Atajo: el panel debe aparecer y recibir el foco.
    $readyAt = $watch.ElapsedMilliseconds
    [BoetosNative.Native]::CtrlShiftSpace()
    $limit = $watch.Elapsed.TotalSeconds + $PanelTimeoutSec
    while ($watch.Elapsed.TotalSeconds -lt $limit) {
        $panel = Find-PanelWindow (Get-AppWindows $process.Id)
        if (($null -ne $panel) -and $panel.Visible) { break }
        Start-Sleep -Milliseconds 100
    }
    $report.shortcut_to_panel_ms = [int] $watch.ElapsedMilliseconds - $readyAt
    $report.panel_opened = ($null -ne $panel) -and $panel.Visible
    Start-Sleep -Milliseconds 1200
    $report.panel_focused = ($null -ne $panel) -and ([BoetosNative.Native]::Foreground() -eq $panel.Handle)

    # 3. Escribir en el panel: el texto debe entrar sin más, por tener el foco un campo.
    if ($report.panel_focused -and $TypedText) {
        $beforeTyping = New-WindowBitmap $panel
        try {
            [System.Windows.Forms.SendKeys]::SendWait($TypedText)
            Start-Sleep -Milliseconds 800
            $afterTyping = New-WindowBitmap $panel
            try { $report.typed_text_changed_panel = ((Measure-ChangedPixels $beforeTyping $afterTyping) -gt 20) }
            finally { $afterTyping.Dispose() }
        }
        finally { $beforeTyping.Dispose() }
    }
    if ($report.panel_opened -and $report.panel_focused -and $TypedText -and
        -not ($report.typed_text_changed_panel -eq $true)) {
        # Segunda prueba: si el texto no entró solo, se hace clic en el primer campo
        # de texto y se repite. Distingue «la detección no funciona» de «el panel no
        # enfoca el campo al abrirse».
        $beforeTyping = New-WindowBitmap $panel
        try {
            [BoetosNative.Native]::ClickClient($panel.Handle, $panel.ClientWidth, $panel.ClientHeight, $FieldX, $FieldY)
            Start-Sleep -Milliseconds 400
            [System.Windows.Forms.SendKeys]::SendWait($TypedText)
            Start-Sleep -Milliseconds 800
            $afterTyping = New-WindowBitmap $panel
            try { $report.typed_text_changed_after_click = ((Measure-ChangedPixels $beforeTyping $afterTyping) -gt 20) }
            finally { $afterTyping.Dispose() }
        }
        finally { $beforeTyping.Dispose() }
    }
    $report.screenshots_panel = Save-VisibleWindows (Get-AppWindows $process.Id) 'panel'
}
finally {
    Stop-Boetos $process
}
$report | ConvertTo-Json -Depth 5
