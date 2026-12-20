# Reconoce un WAV (PCM 16 kHz mono) con el reconocimiento de voz de Windows (SAPI, sin red).
# Salida: el texto en UTF-8. Códigos de salida: 3 = no hay reconocedor instalado para ese idioma.
param([string]$Wav, [string]$Language)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Speech
if (-not $Language) { $Language = (Get-Culture).TwoLetterISOLanguageName }
$installed = [System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers() |
    Where-Object { $_.Culture.TwoLetterISOLanguageName -eq $Language } | Select-Object -First 1
if (-not $installed) { [Console]::Error.WriteLine('no_recognizer'); exit 3 }
$engine = New-Object System.Speech.Recognition.SpeechRecognitionEngine($installed)
try {
    $engine.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar))
    $engine.SetInputToWaveFile($Wav)
    $parts = @()
    while ($true) {
        $result = $engine.Recognize()
        if ($null -eq $result) { break }
        $parts += $result.Text
    }
    [Console]::Out.Write(($parts -join ' '))
} finally {
    $engine.Dispose()
}