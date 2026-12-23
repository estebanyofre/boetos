<#
.SYNOPSIS
    Genera los instaladores de Boetos para Windows (MSI y, si se pide, NSIS).

.DESCRIPTION
    Compila el frontend, empaqueta la app con Tauri y deja cada instalador en `installer/` junto
    con su suma SHA-256. Tauri descarga WiX Toolset v3 o NSIS la primera vez, así que necesita red.
    Es la misma receta que usa .github/workflows/release.yml al subir un tag.
    No instala ni modifica nada en el sistema: solo compila y copia el resultado.

    Respeta CARGO_TARGET_DIR si está definida (útil cuando el disco del proyecto se llena).

.PARAMETER SkipFrontend
    Reutiliza `dist/` ya compilado en lugar de volver a correr `npm run build`.

.PARAMETER OutDir
    Carpeta donde se copian los instaladores (por defecto `installer/` en la raíz del repo).

.PARAMETER Bundles
    Formatos a generar: `msi` (por defecto), `nsis` o los dos. Para pasar los dos hay que llamarlo
    desde PowerShell: `pwsh -File` no separa listas.

.EXAMPLE
    pwsh -File scripts\build-installer.ps1

.EXAMPLE
    .\scripts\build-installer.ps1 -Bundles msi, nsis
#>
param(
    [switch] $SkipFrontend,
    [string] $OutDir,
    [ValidateSet('msi', 'nsis')]
    [string[]] $Bundles = @('msi')
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path -Parent $PSScriptRoot
if (-not $OutDir) { $OutDir = Join-Path $root 'installer' }

function Require-Tool([string] $Name, [string] $Hint) {
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) { throw "Falta '$Name'. $Hint" }
}

if ($env:OS -ne 'Windows_NT') { throw 'Los instaladores solo se generan en Windows.' }
Require-Tool node 'Instalá Node (versión de .node-version).'
Require-Tool npm 'Viene con Node.'
Require-Tool cargo 'Instalá Rust con rustup (versión de rust-toolchain.toml).'

$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousCl = $env:CL
Push-Location $root
try {
    if (-not (Test-Path (Join-Path $root 'node_modules'))) {
        Write-Host '== npm ci' -ForegroundColor Cyan
        npm ci
        if ($LASTEXITCODE -ne 0) { throw 'npm ci falló.' }
    }

    if (-not $SkipFrontend -or -not (Test-Path (Join-Path $root 'dist'))) {
        Write-Host '== Frontend (npm run build)' -ForegroundColor Cyan
        npm run build
        if ($LASTEXITCODE -ne 0) { throw 'El frontend no compiló.' }
    }

    Write-Host '== Avisos de licencias de terceros' -ForegroundColor Cyan
    node scripts/third-party-licenses.mjs src-tauri/gen/THIRD_PARTY_LICENSES.txt
    if ($LASTEXITCODE -ne 0) { throw 'No se pudieron generar los avisos de licencias.' }

    $formats = $Bundles -join ','
    Write-Host "== Empaquetado (tauri build --bundles $formats)" -ForegroundColor Cyan
    $started = Get-Date
    # Rust graba en el ejecutable las rutas de compilación, con el nombre de usuario de quien compila.
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    # Si coinciden varios prefijos vale el último: van del más general al más específico.
    $flags = @("$env:RUSTFLAGS" -split ' ' | Where-Object { $_ }) + @(
        "--remap-path-prefix=$HOME=home"
        "--remap-path-prefix=$cargoHome=cargo"
        "--remap-path-prefix=$root=boetos"
        "--remap-path-prefix=$target=target"
    )
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    # Lo mismo para las dependencias en C: MSVC lee `CL` en cada llamada. Algunas usan la ruta corta (CARGO~1).
    $fso = New-Object -ComObject Scripting.FileSystemObject
    $prefixes = @($cargoHome, $HOME) | ForEach-Object { $_; $fso.GetFolder($_).ShortPath } | Select-Object -Unique
    $trims = $prefixes | ForEach-Object { '/d1trimfile:"{0}"' -f $_ }
    $env:CL = (@($previousCl) + $trims -join ' ').Trim()
    npm run tauri -- build --bundles $formats --config src-tauri/tauri.bundle.conf.json
    if ($LASTEXITCODE -ne 0) { throw 'tauri build falló.' }
    $binary = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes((Join-Path $target 'release\boetos.exe')))
    if ($binary.Contains($HOME)) { Write-Warning "El ejecutable contiene rutas de ${HOME}: no lo publiques." }

    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

    foreach ($bundle in $Bundles) {
        $folder = Join-Path $target "release\bundle\$bundle"
        $filter = if ($bundle -eq 'msi') { '*.msi' } else { '*-setup.exe' }
        # Solo vale el de esta corrida: la carpeta conserva los de versiones anteriores.
        $built = Get-ChildItem -Path $folder -Filter $filter -ErrorAction SilentlyContinue |
            Where-Object LastWriteTime -ge $started |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if (-not $built) { throw "No se generó el instalador $bundle en $folder." }

        $copy = Join-Path $OutDir $built.Name
        Copy-Item -LiteralPath $built.FullName -Destination $copy -Force
        $hash = (Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash
        # Con LF: `sha256sum --check` toma un CR final como parte del nombre.
        "$hash  $($built.Name)`n" | Set-Content -LiteralPath "$copy.sha256" -Encoding ascii -NoNewline

        Write-Host ''
        Write-Host "Instalador: $copy" -ForegroundColor Green
        Write-Host ("Tamaño:     {0:N1} MiB" -f ($built.Length / 1MB))
        Write-Host "SHA-256:    $hash"
    }
    Write-Host 'Para instalar: doble clic al archivo; el .msi también con `msiexec /i "<ruta>"`.'
}
finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    $env:CL = $previousCl
    Pop-Location
}
