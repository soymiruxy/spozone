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

function Download-Fast([string]$Url, [string]$OutFile) {
    $curl = Get-Command curl.exe -ErrorAction SilentlyContinue
    if ($curl) {
        & $curl.Source -fsSL --retry 3 --retry-delay 2 $Url -o $OutFile
        return ($LASTEXITCODE -eq 0 -and (Test-Path $OutFile))
    }
    Invoke-WebRequest -Uri $Url -OutFile $OutFile -UseBasicParsing
    return (Test-Path $OutFile)
}

function Find-7z {
    $cmd = Get-Command 7z.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($p in @("$env:ProgramFiles\7-Zip\7z.exe", "${env:ProgramFiles(x86)}\7-Zip\7z.exe")) {
        if ($p -and (Test-Path $p)) { return $p }
    }
    return $null
}

function Find-ExistingTool([string]$Tool) {
    $paths = switch ($Tool) {
        "mpv" {
            @(
                (Join-Path $ToolsDir "mpv.exe"),
                "$env:ProgramFiles\MPV Player\mpv.exe",
                "$env:ProgramFiles\mpv\mpv.exe",
                "${env:ProgramFiles(x86)}\MPV Player\mpv.exe",
                "$env:LOCALAPPDATA\Programs\MPV Player\mpv.exe"
            )
        }
        "ffmpeg" {
            @(
                (Join-Path $ToolsDir "ffmpeg.exe"),
                "$env:ProgramFiles\ffmpeg\bin\ffmpeg.exe",
                "C:\ffmpeg\bin\ffmpeg.exe"
            )
        }
        "yt-dlp" { @( (Join-Path $ToolsDir "yt-dlp.exe") ) }
        default { @() }
    }
    foreach ($p in $paths) {
        if ($p -and (Test-Path $p)) { return $p }
    }
    return $null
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
    $bundled = Join-Path $ToolsDir "python\python.exe"
    if (Test-Path $bundled) {
        return $bundled
    }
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
Write-Host "=== Spozone: instalacion rapida de dependencias ===" -ForegroundColor Magenta
Write-Host ""

foreach ($dep in $selected) {
    switch ($dep) {
        "yt-dlp" {
            if (Find-ExistingTool "yt-dlp") {
                Write-Host "yt-dlp ya esta instalado." -ForegroundColor Green
                continue
            }
            Write-Host "Descargando la ultima version oficial de yt-dlp..." -ForegroundColor Cyan
            $dest = Join-Path $ToolsDir "yt-dlp.exe"
            try {
                if (Download-Fast "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe" $dest) {
                    Write-Host "yt-dlp instalado en $dest" -ForegroundColor Green
                } else {
                    throw "descarga fallida"
                }
            } catch {
                if (-not (Install-WingetPkg "yt-dlp.yt-dlp" "yt-dlp" $true)) {
                    Write-Host "No se pudo instalar yt-dlp automaticamente." -ForegroundColor Red
                    $failed.Add("yt-dlp")
                }
            }
        }
        "ffmpeg" {
            if (Find-ExistingTool "ffmpeg") {
                Write-Host "FFmpeg ya esta instalado." -ForegroundColor Green
                continue
            }
            Write-Host "Descargando FFmpeg (essentials, rapido)..." -ForegroundColor Cyan
            $zip = Join-Path $env:TEMP "spozone-ffmpeg.zip"
            $ext = Join-Path $env:TEMP "spozone-ffmpeg-extract"
            try {
                if (Test-Path $ext) { Remove-Item -Recurse -Force $ext }
                if (-not (Download-Fast "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip" $zip)) {
                    throw "descarga fallida"
                }
                Expand-Archive -Path $zip -DestinationPath $ext -Force
                $ff = Get-ChildItem -Path $ext -Filter "ffmpeg.exe" -Recurse | Select-Object -First 1
                if ($ff) {
                    Copy-Item -Force $ff.FullName (Join-Path $ToolsDir "ffmpeg.exe")
                    Write-Host "FFmpeg instalado en $ToolsDir\ffmpeg.exe" -ForegroundColor Green
                } else {
                    throw "ffmpeg.exe no encontrado"
                }
            } catch {
                if (-not (Install-WingetPkg "Gyan.FFmpeg" "FFmpeg" $false)) {
                    Write-Host "No se pudo instalar FFmpeg automaticamente." -ForegroundColor Red
                    $failed.Add("FFmpeg")
                }
            } finally {
                Remove-Item -Force -ErrorAction SilentlyContinue $zip
                Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $ext
            }
        }
        "mpv" {
            $existing = Find-ExistingTool "mpv"
            if ($existing) {
                Write-Host "mpv ya esta instalado en $existing" -ForegroundColor Green
                continue
            }
            $sevenZip = Find-7z
            $mpvOk = $false
            if ($sevenZip) {
                Write-Host "Descargando mpv portable (directo, sin UAC)..." -ForegroundColor Cyan
                $arc = Join-Path $env:TEMP "spozone-mpv.7z"
                $ext = Join-Path $env:TEMP "spozone-mpv-extract"
                try {
                    if (Test-Path $ext) { Remove-Item -Recurse -Force $ext }
                    $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest" -UseBasicParsing
                    $asset = $rel.assets | Where-Object { $_.name -match "^mpv-x86_64-\d{8}-git-.*\.7z$" } | Select-Object -First 1
                    if ($asset -and (Download-Fast $asset.browser_download_url $arc)) {
                        & $sevenZip x $arc "-o$ext" -y | Out-Null
                        $mpvExe = Get-ChildItem -Path $ext -Filter "mpv.exe" -Recurse | Select-Object -First 1
                        if ($mpvExe) {
                            Copy-Item -Force $mpvExe.FullName (Join-Path $ToolsDir "mpv.exe")
                            Get-ChildItem -Path $mpvExe.DirectoryName -Filter "*.dll" | ForEach-Object {
                                Copy-Item -Force $_.FullName (Join-Path $ToolsDir $_.Name)
                            }
                            Write-Host "mpv instalado en $ToolsDir\mpv.exe" -ForegroundColor Green
                            $mpvOk = $true
                        }
                    }
                } catch {
                } finally {
                    Remove-Item -Force -ErrorAction SilentlyContinue $arc
                    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $ext
                }
            }
            if (-not $mpvOk) {
                if (Install-WingetPkg "shinchiro.mpv" "mpv" $true) {
                    Write-Host "mpv instalado correctamente." -ForegroundColor Green
                } else {
                    Write-Host "No se pudo instalar mpv automaticamente." -ForegroundColor Red
                    Write-Host "Puedes descargarlo en: https://github.com/shinchiro/mpv-winbuild-cmake/releases" -ForegroundColor Yellow
                    $failed.Add("mpv")
                }
            }
        }
        "python" {
            if (Find-RealPython) {
                Write-Host "Python ya esta instalado." -ForegroundColor Green
                continue
            }
            Write-Host "Descargando Python 3.12 portable..." -ForegroundColor Cyan
            $pyZip = Join-Path $env:TEMP "spozone-python.zip"
            $pyDir = Join-Path $ToolsDir "python"
            try {
                if (Download-Fast "https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip" $pyZip) {
                    New-Item -ItemType Directory -Force -Path "$pyDir\Lib\site-packages" | Out-Null
                    Expand-Archive -Path $pyZip -DestinationPath $pyDir -Force
                    $pth = Get-ChildItem -Path $pyDir -Filter "python*._pth" | Select-Object -First 1
                    if ($pth) {
                        $lines = (Get-Content -Path $pth.FullName) -replace "^#import site", "import site"
                        if ($lines -notcontains "Lib\site-packages") { $lines += "Lib\site-packages" }
                        Set-Content -Path $pth.FullName -Value $lines -Encoding ascii
                    }
                    $whlZip = Join-Path $env:TEMP "spozone-ytdlp.zip"
                    $pypi = Invoke-RestMethod -Uri "https://pypi.org/pypi/yt-dlp/json" -UseBasicParsing
                    $whl = $pypi.urls | Where-Object { $_.packagetype -eq "bdist_wheel" -and $_.filename -match "py3-none-any\.whl$" } | Select-Object -First 1
                    if ($whl -and (Download-Fast $whl.url $whlZip)) {
                        Expand-Archive -Path $whlZip -DestinationPath "$pyDir\Lib\site-packages" -Force
                        Remove-Item -Force -ErrorAction SilentlyContinue $whlZip
                    }
                    Write-Host "Python portable instalado en $pyDir" -ForegroundColor Green
                } else {
                    throw "descarga fallida"
                }
            } catch {
                if (-not (Install-WingetPkg "Python.Python.3.13" "Python 3.13" $true)) {
                    Write-Host "No se pudo instalar Python automaticamente." -ForegroundColor Red
                    $failed.Add("Python")
                }
            } finally {
                Remove-Item -Force -ErrorAction SilentlyContinue $pyZip
            }
        }
    }
}

$pyExe = Find-RealPython
if ($pyExe -and $pyExe -notlike "$ToolsDir\python\*" -and ($selected -contains "python" -or $selected -contains "yt-dlp")) {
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
