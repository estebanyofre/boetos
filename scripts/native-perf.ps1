# Mide CPU y memoria del árbol de procesos de Boetos en Windows (PERF-01).
#
# Lanza la app (usar el ejecutable release), espera a que esté lista y muestrea
# dos escenarios: «avatar_idle» (avatar visible, panel oculto) y «panel_open»
# (panel abierto con el atajo). Para cada uno informa la mediana y el p95 de CPU
# y el working set privado del árbol. Cierra el proceso al terminar.
#
# Uso: scripts/native-perf.ps1 [-Exe <ruta>] [-SampleSeconds 60] [-ValidateOnly]
# No sustituye el protocolo de Docs/PERFORMANCE.md: sirve como primera referencia
# y para comparar antes y después de un cambio en el mismo equipo.

param(
    [string] $Exe = 'target\release\boetos.exe',
    [string] $OutDir = (Join-Path $env:LOCALAPPDATA 'Temp\opencode\boetos-native-perf'),
    [int] $SampleSeconds = 30,
    [int] $SampleIntervalMs = 1000,
    [int] $SettleSeconds = 5,
    # BOETOS_TRAY_ONLY=1: sólo bandeja, sin avatar. BOETOS_LAZY_PANEL=1: el panel
    # se crea bajo demanda en lugar de precrearse oculto.
    [switch] $TrayOnly,
    [switch] $LazyPanel,
    [switch] $ValidateOnly
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'native-win.ps1')

if ($ValidateOnly) { 'native-perf: sintaxis y codigo nativo correctos'; return }

function Get-ProcessTree([int] $RootId) {
    $all = @(Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId)
    $ids = [System.Collections.Generic.List[int]]::new()
    $ids.Add($RootId)
    for ($i = 0; $i -lt $ids.Count; $i++) {
        foreach ($item in $all) {
            if ($item.ParentProcessId -eq $ids[$i] -and -not $ids.Contains([int] $item.ProcessId)) { $ids.Add([int] $item.ProcessId) }
        }
    }
    return ,$ids
}

function Get-Percentile([double[]] $Values, [double] $Fraction) {
    if ($Values.Count -eq 0) { return $null }
    $sorted = @($Values | Sort-Object)
    $index = [Math]::Ceiling($Fraction * $sorted.Count) - 1
    if ($index -lt 0) { $index = 0 }
    return $sorted[$index]
}

function Measure-Scenario([string] $Name, [int] $Seconds, [ref] $TreeIds) {
    $cpu = [System.Collections.Generic.List[double]]::new()
    $memory = [System.Collections.Generic.List[double]]::new()
    $byProcess = @{}
    $cpuByProcess = @{}
    $previousByProcess = @{}
    $previousCpu = $null
    $previousAt = $null
    $samples = [int] [Math]::Floor($Seconds * 1000 / $SampleIntervalMs)
    for ($i = 0; $i -le $samples; $i++) {
        if ($i % 5 -eq 0) { $TreeIds.Value = Get-ProcessTree $script:RootId }
        $totalCpu = 0.0
        $totalMemory = 0.0
        $currentByProcess = @{}
        foreach ($id in $TreeIds.Value) {
            $process = Get-Process -Id $id -ErrorAction SilentlyContinue
            if ($null -eq $process) { continue }
            $totalCpu += $process.TotalProcessorTime.TotalMilliseconds
            $private = [double] [BoetosNative.Native]::PrivateWorkingSet([uint32] $id)
            $totalMemory += $private
            $key = '{0}:{1}' -f $process.ProcessName, $id
            $currentByProcess[$key] = $process.TotalProcessorTime.TotalMilliseconds
            if (-not $byProcess.ContainsKey($key)) { $byProcess[$key] = 0.0 }
            if ($private -gt $byProcess[$key]) { $byProcess[$key] = $private }
            $process.Dispose()
        }
        $now = [System.Diagnostics.Stopwatch]::GetTimestamp()
        if ($null -ne $previousAt) {
            $elapsed = ($now - $previousAt) * 1000.0 / [System.Diagnostics.Stopwatch]::Frequency
            $cpu.Add(($totalCpu - $previousCpu) / $elapsed * 100.0)
            $memory.Add($totalMemory)
            foreach ($key in $currentByProcess.Keys) {
                if (-not $previousByProcess.ContainsKey($key)) { continue }
                if (-not $cpuByProcess.ContainsKey($key)) { $cpuByProcess[$key] = [System.Collections.Generic.List[double]]::new() }
                $cpuByProcess[$key].Add(($currentByProcess[$key] - $previousByProcess[$key]) / $elapsed * 100.0)
            }
        }
        $previousByProcess = $currentByProcess
        $previousCpu = $totalCpu
        $previousAt = $now
        if ($i -lt $samples) { Start-Sleep -Milliseconds $SampleIntervalMs }
    }
    $cores = [Environment]::ProcessorCount
    $processes = @()
    foreach ($key in ($byProcess.Keys | Sort-Object)) {
        $parts = $key.Split(':')
        $values = @()
        if ($cpuByProcess.ContainsKey($key)) { $values = $cpuByProcess[$key].ToArray() }
        $processes += [ordered]@{
            name = $parts[0]; pid = [int] $parts[1]
            private_working_set_peak_bytes = [long] $byProcess[$key]
            cpu_percent_of_one_core_median = $(if ($values.Count -gt 0) { [Math]::Round((Get-Percentile $values 0.5), 3) } else { $null })
            cpu_percent_of_one_core_p95 = $(if ($values.Count -gt 0) { [Math]::Round((Get-Percentile $values 0.95), 3) } else { $null })
        }
    }
    return [ordered]@{
        scenario = $Name
        samples = $cpu.Count
        cpu_percent_of_one_core_median = [Math]::Round((Get-Percentile $cpu.ToArray() 0.5), 3)
        cpu_percent_of_one_core_p95 = [Math]::Round((Get-Percentile $cpu.ToArray() 0.95), 3)
        cpu_percent_of_machine_median = [Math]::Round((Get-Percentile $cpu.ToArray() 0.5) / $cores, 4)
        cpu_percent_of_machine_p95 = [Math]::Round((Get-Percentile $cpu.ToArray() 0.95) / $cores, 4)
        private_working_set_median_bytes = [long] (Get-Percentile $memory.ToArray() 0.5)
        private_working_set_peak_bytes = [long] (Get-Percentile $memory.ToArray() 1.0)
        processes = $processes
    }
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$stdout = Join-Path $OutDir 'stdout.log'
$stderr = Join-Path $OutDir 'stderr.log'
$watch = [System.Diagnostics.Stopwatch]::StartNew()
$report = [ordered]@{ exe = $Exe; sample_interval_ms = $SampleIntervalMs; cores = [Environment]::ProcessorCount; scenarios = @() }
$process = $null
$env:BOETOS_TRAY_ONLY = $(if ($TrayOnly) { '1' } else { $null })
$env:BOETOS_LAZY_PANEL = $(if ($LazyPanel) { '1' } else { $null })
try {
    $process = Start-Boetos $Exe $stdout $stderr
    $script:RootId = $process.Id
    [void] (Wait-BoetosReady $process 60 $watch -RequireAvatar (-not $TrayOnly) -RequirePanel (-not $LazyPanel))
    $tree = Get-ProcessTree $process.Id
    Start-Sleep -Seconds $SettleSeconds
    $report.scenarios += Measure-Scenario $(if ($TrayOnly) { 'tray_only' } else { 'avatar_idle' }) $SampleSeconds ([ref] $tree)

    if (-not $TrayOnly) {
        $panelBefore = Find-PanelWindow (Get-AppWindows $process.Id)
        [BoetosNative.Native]::CtrlShiftSpace()
        Start-Sleep -Seconds 2
        $panel = Find-PanelWindow (Get-AppWindows $process.Id)
        $report.panel_opened = ($null -ne $panel) -and $panel.Visible
        $report.panel_created_on_demand = ($null -eq $panelBefore) -and ($null -ne $panel)
        Start-Sleep -Seconds $SettleSeconds
        $report.scenarios += Measure-Scenario 'panel_open' $SampleSeconds ([ref] $tree)
    }
}
finally {
    Stop-Boetos $process
    $env:BOETOS_TRAY_ONLY = $null
    $env:BOETOS_LAZY_PANEL = $null
}
$report | ConvertTo-Json -Depth 6
