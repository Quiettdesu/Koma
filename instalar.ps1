# Instala o actualiza Koma en Windows, sin permisos de administrador. En PowerShell:
#   irm https://raw.githubusercontent.com/Quiettdesu/Koma/main/instalar.ps1 | iex
# Usa el instalador, no el Koma.exe suelto: así queda en el menú Inicio y se quita desde
# Configuración > Aplicaciones. Bajado así, Windows no muestra «Windows protegió su PC».
# Todo en una función: si la descarga de este archivo se corta, no corre nada.
function Install-Koma {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # Con la barra, PowerShell 5 descarga muchísimo más lento.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $base = if ($env:KOMA_DESCARGA) { $env:KOMA_DESCARGA } else { 'https://github.com/Quiettdesu/Koma/releases/latest/download' }
    $work = Join-Path ([IO.Path]::GetTempPath()) "koma-$([guid]::NewGuid())"
    $exe = Join-Path $work 'Koma-Setup.exe'
    New-Item -ItemType Directory $work | Out-Null
    try {
        Write-Host 'Descargando Koma... / Downloading Koma...'
        try {
            foreach ($file in $exe, "$exe.sha256") {
                Invoke-WebRequest -UseBasicParsing "$base/$(Split-Path -Leaf $file)" -OutFile $file
            }
        } catch {
            throw 'No se pudo descargar Koma. Probá de nuevo. / Koma could not be downloaded. Try again.'
        }
        if ((Get-FileHash $exe).Hash -ne (-split (Get-Content "$exe.sha256" -Raw))[0]) {
            throw 'La descarga llegó dañada. Probá de nuevo. / The download is damaged. Try again.'
        }
        if ((Start-Process -Wait -PassThru $exe /S).ExitCode -ne 0) {
            throw 'No se pudo instalar. Si Koma está abierta, cerrala y probá de nuevo. / Koma could not be installed. If it is open, close it and try again.'
        }
        Write-Host 'Listo: Koma ya está en el menú Inicio. / Done: Koma is in your Start menu.'
    } catch {
        Write-Host $_ -ForegroundColor Red
    } finally {
        Remove-Item -Recurse -Force $work
    }
}
Install-Koma
