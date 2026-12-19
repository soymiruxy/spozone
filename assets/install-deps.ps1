param(
    [Parameter(Mandatory = $true)]
    [string]$ToolsDir,
    [string]$Deps = ""
)

$ErrorActionPreference = "Continue"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Host.UI.RawUI.WindowTitle = "Spozone - Instalando dependencias"
New-Item -ItemType Directory -Force -Path $ToolsDir | Out-Null

$selected = @($Deps -split "," | ForEach-Object { $_.Trim().ToLowerInvariant() } | Where-Object { $_ -ne "" })
if ($selected.Count -eq 0) {
    exit 0
}

function Has-Winget {
    return [bool](Get-Command winget.exe -ErrorAction SilentlyContinue)
}

function Install-WingetPkg([string]$Id, [string]$Label, [bool]$TryUserScope) {
    if (-not (Has-Winget)) {
        return $false
    }
    Write-Host "Instalando $Label ($Id)..." -ForegroundColor Cyan
    if ($TryUserScope) {
        winget install -e --id $Id --scope user --accept-package-agreements --accept-source-agreements --disable-interactivity
        if ($LASTEXITCODE -eq 0) {
            return $true
        }
    }
    winget install -e --id $Id --accept-package-agreements --accept-source-agreements --disable-interactivity
    return ($LASTEXITCODE -eq 0)
}

function Find-RealPython {
    $candidates = @()
    foreach ($cmd in @("python3.exe", "python.exe")) {
        $found = Get-Command $cmd -ErrorAction SilentlyContinue
        if ($found -and $found.Source -notmatch "WindowsApps") {
            $candidates += $found.Source
        }
    }
    if ($env:LOCALAPPDATA) {
        $pyDir = Join-Path $env:LOCALAPPDATA "Programs\Python"
        if (Test-Path $pyDir) {
            $candidates += Get-ChildItem -Path $pyDir -Filter "python.exe" -Recurse -Depth 2 -ErrorAction SilentlyContinue |
                Select-Object -ExpandProperty FullName
        }
    }
    if ($env:ProgramFiles) {
        $candidates += Get-ChildItem -Path $env:ProgramFiles -Filter "python.exe" -Recurse -Depth 2 -ErrorAction SilentlyContinue |
            Select-Object -ExpandProperty FullName
    }
    return ($candidates | Select-Object -First 1)
}

$failed = New-Object System.Collections.Generic.List[string]

Write-Host ""
Write-Host "=== Spozone: instalacion de dependencias ===" -ForegroundColor Magenta
Write-Host ""

foreach ($dep in $selected) {
    switch ($dep) {
        "yt-dlp" {
            Write-Host "Descargando la ultima version oficial de yt-dlp..." -ForegroundColor Cyan
            $dest = Join-Path $ToolsDir "yt-dlp.exe"
            try {
                Invoke-WebRequest -Uri "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe" -OutFile $dest -UseBasicParsing
                Write-Host "yt-dlp instalado en $dest" -ForegroundColor Green
            } catch {
                if (-not (Install-WingetPkg "yt-dlp.yt-dlp" "yt-dlp" $true)) {
                    Write-Host "No se pudo instalar yt-dlp automaticamente." -ForegroundColor Red
                    $failed.Add("yt-dlp")
                }
            }
        }
        "ffmpeg" {
            if (-not (Install-WingetPkg "Gyan.FFmpeg" "FFmpeg" $false)) {
                Write-Host "Intentando descarga directa de FFmpeg..." -ForegroundColor Cyan
                $zip = Join-Path $env:TEMP "spozone-ffmpeg.zip"
                $ext = Join-Path $env:TEMP "spozone-ffmpeg-extract"
                try {
                    if (Test-Path $ext) { Remove-Item -Recurse -Force $ext }
                    Invoke-WebRequest -Uri "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip" -OutFile $zip -UseBasicParsing
                    Expand-Archive -Path $zip -DestinationPath $ext -Force
                    $ff = Get-ChildItem -Path $ext -Filter "ffmpeg.exe" -Recurse | Select-Object -First 1
                    if ($ff) {
                        Copy-Item -Force $ff.FullName (Join-Path $ToolsDir "ffmpeg.exe")
                        Write-Host "FFmpeg instalado en $ToolsDir\ffmpeg.exe" -ForegroundColor Green
                    } else {
                        throw "ffmpeg.exe no encontrado"
                    }
                } catch {
                    Write-Host "No se pudo instalar FFmpeg automaticamente." -ForegroundColor Red
                    $failed.Add("FFmpeg")
                } finally {
                    Remove-Item -Force -ErrorAction SilentlyContinue $zip
                    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $ext
                }
            } else {
                Write-Host "FFmpeg instalado correctamente." -ForegroundColor Green
            }
        }
        "mpv" {
            if (Install-WingetPkg "shinchiro.mpv" "mpv" $true) {
                Write-Host "mpv instalado correctamente." -ForegroundColor Green
            } else {
                Write-Host "No se pudo instalar mpv automaticamente (requiere WinGet)." -ForegroundColor Red
                Write-Host "Puedes descargarlo en: https://github.com/shinchiro/mpv-winbuild-cmake/releases" -ForegroundColor Yellow
                $failed.Add("mpv")
            }
        }
        "python" {
            if (Install-WingetPkg "Python.Python.3.13" "Python 3.13" $true) {
                Write-Host "Python instalado correctamente." -ForegroundColor Green
            } else {
                Write-Host "No se pudo instalar Python automaticamente." -ForegroundColor Red
                $failed.Add("Python")
            }
        }
    }
}

$pyExe = Find-RealPython
if ($pyExe -and ($selected -contains "python" -or $selected -contains "yt-dlp")) {
    Write-Host "Actualizando el modulo yt-dlp para carga rapida..." -ForegroundColor Cyan
    & $pyExe -m pip install -U --quiet yt-dlp
}

Write-Host ""
if ($failed.Count -gt 0) {
    Write-Host ("Faltaron dependencias por instalar: " + ($failed -join ", ")) -ForegroundColor Yellow
    Write-Host "Presiona Enter para continuar..."
    [void][System.Console]::ReadLine()
    exit 1
} else {
    Write-Host "Listo! Todas las dependencias fueron instaladas." -ForegroundColor Green
    Start-Sleep -Seconds 2
    exit 0
}
