<#
.SYNOPSIS
  Mide CPU y memoria en reposo del árbol de procesos de Boetos (PERF-01: M1 y M2).

.DESCRIPTION
  Lanza el ejecutable con datos aislados y sin proveedor configurado: no hace ninguna llamada a un
  modelo. Espera a que se estabilice, toma el tiempo de CPU de cada proceso del árbol (la app y sus
  WebView2) al principio y al final, y lo informa como porcentaje de UN núcleo. La memoria es el
  conjunto de trabajo privado (la columna «Memoria» del Administrador de tareas).
  No corre si hay otro Boetos abierto; al terminar cierra el que lanzó.

.PARAMETER Exe
  Ejecutable a medir. Por defecto, el de release con el frontend incluido:
  cargo build --release -p boetos --locked --features custom-protocol

.PARAMETER TrayOnly
  Oculta el avatar (`BOETOS_TRAY_ONLY=1`): mide solo la bandeja.

.EXAMPLE
  pwsh -File scripts\measure-idle.ps1 -SettleSeconds 60 -SampleSeconds 180
#>
param(
    [string] $Exe = (Join-Path $PSScriptRoot '..\target\release\boetos.exe'),
    [int] $SettleSeconds = 60,
    [int] $SampleSeconds = 180,
    [switch] $TrayOnly
)

$ErrorActionPreference = 'Stop'
if (Get-Process boetos -ErrorAction SilentlyContinue) {
    throw 'Hay un Boetos abierto: cerralo antes de medir.'
}
$data = Join-Path ([IO.Path]::GetTempPath()) "boetos-idle-$([guid]::NewGuid().ToString('N'))"
$null = New-Item -ItemType Directory $data

function Get-Tree([int] $root) {
    $all = Get-CimInstance Win32_Process
    $tree = @($all | Where-Object ProcessId -EQ $root)
    for ($i = 0; $i -lt $tree.Count; $i++) {
        $tree += @($all | Where-Object { $_.ParentProcessId -eq $tree[$i].ProcessId -and $_.ProcessId -ne $root })
    }
    $tree
}

# 100 ns por unidad; se lee del proceso vivo, no de un contador de rendimiento.
function Get-Cpu($process) { ($process.KernelModeTime + $process.UserModeTime) / 1e4 }

$env:BOETOS_DATA_DIR = $data
if ($TrayOnly) { $env:BOETOS_TRAY_ONLY = '1' }
$app = Start-Process -FilePath $Exe -PassThru
try {
    Start-Sleep -Seconds $SettleSeconds
    $before = @{}
    foreach ($process in Get-Tree $app.Id) { $before[$process.ProcessId] = Get-Cpu $process }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $SampleSeconds
    $after = Get-Tree $app.Id
    $elapsed = $clock.Elapsed.TotalMilliseconds
    $memory = @{}
    Get-CimInstance Win32_PerfFormattedData_PerfProc_Process |
        ForEach-Object { $memory[[uint32] $_.IDProcess] = $_.WorkingSetPrivate / 1MB }

    $rows = foreach ($process in $after) {
        $kind = if ($process.ProcessId -eq $app.Id) { 'boetos' }
        elseif ($process.CommandLine -match '--type=(\S+)') {
            if ($process.CommandLine -match '--utility-sub-type=(\S+)') { $Matches[1] } else { $Matches[1] }
        }
        else { 'webview2 (principal)' }
        [pscustomobject]@{
            Proceso = $kind
            CpuPct  = [math]::Round(100 * ((Get-Cpu $process) - ($before[$process.ProcessId] ?? 0)) / $elapsed, 2)
            MemMB   = [math]::Round($memory[[uint32] $process.ProcessId], 1)
        }
    }
    $rows | Sort-Object CpuPct -Descending | Format-Table -AutoSize | Out-String | Write-Host
    [pscustomobject]@{
        Escenario = $TrayOnly ? 'solo bandeja' : 'avatar visible'
        Segundos  = $SampleSeconds
        CpuPctDeUnNucleo = [math]::Round(($rows | Measure-Object CpuPct -Sum).Sum, 2)
        MemMB     = [math]::Round(($rows | Measure-Object MemMB -Sum).Sum)
        Procesos  = @($rows).Count
    } | Format-List | Out-String | Write-Host
}
finally {
    taskkill /PID $app.Id /T /F *> $null
    Remove-Item Env:BOETOS_DATA_DIR, Env:BOETOS_TRAY_ONLY -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 2
    Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
}
