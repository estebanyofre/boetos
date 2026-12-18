param(
    [Parameter(Mandatory)]
    [string] $Path
)

$ErrorActionPreference = 'Stop'
$rows = @(Import-Csv -LiteralPath $Path)
if ($rows.Count -eq 0) {
    throw 'El CSV no contiene mediciones. Columnas esperadas: scenario,milliseconds.'
}

foreach ($group in ($rows | Group-Object scenario)) {
    if ([string]::IsNullOrWhiteSpace($group.Name) -or $group.Count -lt 5) {
        throw "Cada escenario requiere nombre y al menos cinco muestras: '$($group.Name)'."
    }

    $samples = @(
        foreach ($row in $group.Group) {
            $value = 0.0
            $valid = [double]::TryParse(
                $row.milliseconds,
                [Globalization.NumberStyles]::Float,
                [Globalization.CultureInfo]::InvariantCulture,
                [ref] $value
            )
            if (-not $valid -or -not [double]::IsFinite($value) -or $value -lt 0) {
                throw "Medición inválida para '$($group.Name)': '$($row.milliseconds)'."
            }
            $value
        }
    )
    [array]::Sort($samples)
    $lowerMiddle = [int][math]::Floor(($samples.Count - 1) / 2)
    $upperMiddle = [int][math]::Ceiling(($samples.Count - 1) / 2)
    $p95Index = [int][math]::Ceiling(0.95 * $samples.Count) - 1

    [pscustomobject]@{
        Scenario = $group.Name
        Samples = $samples.Count
        MedianMs = ($samples[$lowerMiddle] + $samples[$upperMiddle]) / 2
        P95Ms = $samples[$p95Index]
    }
}
