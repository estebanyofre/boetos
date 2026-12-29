# Instala en el teléfono el APK que dejó build-apk.ps1 y abre la app. Conserva la vinculación
# si la versión instalada se firmó en esta misma máquina.
#
# Uso: pwsh -File scripts\install-apk.ps1 [-Apk <ruta>] [-Serial <número de `adb devices`>]
# El teléfono necesita la depuración USB activada y haber aceptado a esta computadora.

param(
    # APK a instalar; por defecto, el más nuevo de installer/.
    [string]$Apk,
    # Teléfono elegido; solo hace falta con más de uno conectado.
    [string]$Serial
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$package = 'app.boetos.mobile'

if (-not $Apk) {
    $Apk = Get-ChildItem (Join-Path $root 'installer') -Filter 'Boetos_*.apk' -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime | Select-Object -Last 1 -ExpandProperty FullName
}
if (-not $Apk -or -not (Test-Path $Apk)) {
    throw 'No hay APK. Generalo primero: pwsh -File scripts\build-apk.ps1'
}

$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { 'C:\Android\Sdk' }
$adb = Join-Path $sdk 'platform-tools\adb.exe'
if (-not (Test-Path $adb)) {
    $adb = (Get-Command adb -ErrorAction SilentlyContinue).Source
    if (-not $adb) { throw 'No se encontró adb. Instalá Android platform-tools o definí ANDROID_HOME.' }
}

$listed = @(& $adb devices | Select-Object -Skip 1 | Where-Object { $_ -match '\S' } |
        ForEach-Object { $id, $state = $_ -split '\s+'; [pscustomobject]@{ Id = $id; State = $state } })
if ($Serial) { $listed = @($listed | Where-Object Id -eq $Serial) }
if ($listed.Count -eq 0) {
    throw 'No hay ningún teléfono. Conectalo por USB con la depuración USB activada.'
}
if ($listed.Count -gt 1) {
    throw "Hay varios aparatos ($($listed.Id -join ', ')). Elegí uno con -Serial."
}
if ($listed[0].State -ne 'device') {
    throw "El teléfono está '$($listed[0].State)'. Desbloquealo y aceptá la depuración USB de esta computadora."
}

$id = $listed[0].Id
Write-Host "==> Instalando $(Split-Path $Apk -Leaf)"
$result = & $adb -s $id install -r $Apk 2>&1 | Out-String
Write-Host $result.Trim()
if ($LASTEXITCODE -ne 0 -or $result -notmatch 'Success') {
    if ($result -match 'INSTALL_FAILED_UPDATE_INCOMPATIBLE') {
        throw "La app instalada se firmó en otra máquina. Desinstalala (adb uninstall $package) y vinculá de nuevo."
    }
    throw 'No se pudo instalar.'
}
& $adb -s $id shell am start -n "$package/.MainActivity" | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Se instaló, pero no se pudo abrir: abrila desde el teléfono.' }
Write-Host 'Instalada y abierta.'
