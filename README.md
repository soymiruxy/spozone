# Spozone

Tu música en una app ligera, rápida y sin anuncios.

Spozone es un reproductor de escritorio hecho en Rust con GTK4 y Libadwaita. Busca el catálogo en Deezer, reproduce el audio desde YouTube Music o SoundCloud usando MPV, muestra letras sincronizadas con LRCLIB y guarda tus playlists, favoritos y descargas directo en tu compu.

## Descargar e instalar

Ve siempre a la última versión en **[Releases](https://github.com/soymiruxy/spozone/releases/latest)** y baja el instalador según tu sistema:

### Windows
- **Instalador (recomendado):** descarga **`Spozone-Setup-x86_64.exe`**, ábrelo y sigue los pasos. Detecta qué herramientas te faltan (`mpv`, `FFmpeg`, `yt-dlp` y `Python 3`), te las muestra en una lista y descarga las versiones más recientes automáticamente (sin reinstalar lo que ya tengas). Crea el acceso directo en el menú Inicio (y opcionalmente en el escritorio) con el logo de Spozone y sin ventana de consola.
  - **Aviso de Windows SmartScreen:** como Spozone todavía no tiene un certificado comercial de firma digital, Windows puede mostrar *"Windows protegió su PC"*. Si lo descargaste desde esta página oficial de Releases, pulsa **Más información → Ejecutar de todas formas**.
- **Portable:** descarga **`spozone-windows-x86_64.zip`**, descomprime la carpeta completa y abre **`spozone.exe`**. (Si te falta `mpv`, `FFmpeg`, `yt-dlp` o `Python 3`, puedes ejecutar `assets\install-deps.ps1`.)

### Linux
- **Ubuntu / Debian / Mint:** descarga **`spozone_0.1.1_amd64.deb`** e instálalo con doble clic o:
  ```bash
  sudo apt install ./spozone_0.1.1_amd64.deb
  ```
  El paquete declara las dependencias del sistema y `apt` las instala automáticamente si faltan.
- **Arch / EndeavourOS / Fedora / openSUSE / Void / Alpine / cualquier Linux:** descarga **`spozone-linux-x86_64.tar.gz`**, descomprímelo y ejecuta:
  ```bash
  ./install.sh
  ```
  Detecta tu gestor de paquetes (`pacman`, `apt-get`, `dnf`, `zypper`, `xbps-install`, `apk`), salta las dependencias ya instaladas, te pide confirmación/contraseña solo si falta alguna y descarga la última versión oficial de `yt-dlp` en `~/.local/bin`. Además agrega el ícono y lanzador de aplicaciones. (Para desinstalarlo sin borrar tu música, ejecuta `./uninstall.sh`.)

> **Barra de título adaptable:** en Windows y escritorios tradicionales (GNOME, KDE, XFCE, etc.) Spozone muestra su barra superior con logo, título y controles de ventana siguiendo la configuración del sistema; en gestores en mosaico (como Niri, Hyprland o Sway) se oculta automáticamente para mantenerse minimalista.

## Qué puedes hacer con Spozone

- **Escuchar sin cortes**: precarga la siguiente canción, tiene cola editable (arrastrar y soltar), repetición y radio automática que sigue el estilo de lo que estás escuchando.
- **Descargar tu música**: baja canciones sueltas o playlists enteras en **MP3, M4A, OPUS o FLAC** con 3 niveles de calidad (`Alta`, `Media`, `Baja`). Todo se ordena en la carpeta `musica/` con una subcarpeta por playlist.
- **Letras sincronizadas**: siguen el verso en tiempo real mientras suena la canción.
- **Playlists y perfiles**: crea y edita tus listas (nombre y portada personalizada), importa enlaces públicos o CSV, y mantén bibliotecas separadas por perfil.
- **Compartir rápido**: desde el menú `⋮` de cualquier canción o de la cola puedes copiar el link de Spotify, YouTube Music o YouTube.
- **Liviano en RAM**: optimizado en Rust para consumir poco incluso con la app abierta en segundo plano.

## Compilar desde el código

Si prefieres compilarlo tú mismo, necesitas Rust (edición 2024), Cargo, pkg-config, las bibliotecas de desarrollo de GTK 4.16+, Libadwaita 1.6+ y SQLite, además de MPV, FFmpeg, Python 3 y yt-dlp.

```bash
cargo build --release --locked
./target/release/spozone
```

Si la aplicación está en la bandeja, sal de ella antes de abrir una compilación nueva. El lanzador de `assets` contiene una ruta local. Ajústala si mueves la carpeta.

## Usar Spozone

- **Perfiles** está debajo de tus playlists. El primer nombre identifica tu biblioteca actual. Cada perfil adicional empieza vacío y tiene archivos, ajustes, cola y favoritos propios. Al cambiar de perfil se guarda la sesión y se vuelve a abrir la app. Deja que terminen las descargas antes de cambiar.
- **Descargar lista** permite elegir formato y calidad. Con «Excluir canciones ya descargadas» activado, se comprueban los archivos registrados de la misma pista o fuente de YouTube. Si coinciden formato y calidad, se usa la copia local o se copia a la otra carpeta. Si desmarcas la casilla y hay canciones guardadas en esa carpeta con otro formato o calidad, Spozone te preguntará antes de empezar. «Cancelar» es la opción predeterminada. «Descargar copias» conserva los archivos anteriores y usa nombres libres como «Artista - Título (1).mp3». «Reemplazar versiones» cambia la última copia de cada canción que tenga ajustes distintos, después de comprobar el audio nuevo. Si cambia el formato, el archivo anterior se envía a la papelera. Las demás canciones se descargan con nombres libres. FLAC no tiene niveles de calidad de audio. Puedes reintentar desde el panel de descargas.
- **Editar playlist** está en los tres puntos de cada playlist local. Permite cambiar el nombre, elegir un JPG, PNG o WebP, usar una portada de tus canciones o montar un mosaico con dos, tres o cuatro. El orden de selección define la composición. La imagen se guarda en tu perfil y puedes restaurar la original. El nombre nuevo no cambia la carpeta de descargas.
- **Añadir toda la playlist a otra playlist** conserva el orden e incluye las repeticiones. El buscador y la lista de destinos aparecen al pie del menú. La lista ajusta su altura al espacio disponible. Si el menú no cabe encima o debajo del botón, se abre a un lado. «Reproducir siguiente» sigue disponible para canciones individuales.
- **Repetición** permite elegir una pista, toda la cola o ninguna. La radio automática retoma las recomendaciones al terminar la cola si no hay repetición. El panel de letras sigue el verso actual cuando hay marcas de tiempo.
- **Buscar** muestra canciones, artistas y álbumes. Pulsa Enter para buscar por letra, consultar una fuente concreta o abrir un enlace. La pestaña de Spotify acepta enlaces públicos y permite abrir su buscador. Las búsquedas directas por texto en su API necesitan la variable de entorno opcional `SPOTIFY_ACCESS_TOKEN` con acceso vigente.
- **Importar música** permite pegar enlaces separados por espacios o saltos de línea y elegir varios archivos CSV UTF-8. La vista previa deja seleccionar las listas antes de escribir en la biblioteca. Puedes usar columnas `Playlist,Título,Artista` o `Playlist URL`. Sin columna de playlist, las canciones se agrupan por nombre de archivo. Se admiten separadores de coma, punto y coma y tabulación.
- La importación lee metadatos públicos. Spotify, Deezer, Apple Music, YouTube y SoundCloud pueden mostrar solo parte de un perfil. También se intentan enlaces de otros servicios como Bandcamp y Mixcloud mediante yt-dlp. Los servicios pueden cambiar su formato, limitar el acceso o requerir sesión. Los datos de un catálogo se usan para buscar el audio reproducible por separado.

## Reproducción

- El botón de recarga junto al corazón busca otra grabación. Cuando hay un identificador de YouTube, se excluye ese vídeo del nuevo intento.
- Spozone prepara hasta dos pistas. Entrega la primera a MPV para continuar al terminar la actual. Si el enlace tarda en llegar, carga la pista por la vía normal. La continuidad depende de la red y de los formatos de audio.
- Una lista importada puede contener canciones sin coincidencia verificada en Deezer. Conservan los datos de Spotify para buscar audio al reproducirlas. El resumen cuenta las omisiones que se pueden detectar en los datos públicos. El proveedor puede limitar el contenido visible.
- Cada lista se guarda en una transacción independiente. Si falla una, se conservan las demás.

## Diagnóstico

```bash
mpv --version
python3 -c 'import yt_dlp; print(yt_dlp.version.__version__)'
yt-dlp --version
SPOZONE_TIMINGS=1 ./target/release/spozone
```

El diagnóstico escribe en la terminal los milisegundos hasta obtener el enlace y hasta el primer evento de reproducción. Ambos tiempos parten de la selección de la pista. Una transición ya preparada solo informa del inicio. Estos tiempos no miden el silencio entre muestras de audio.

La biblioteca original está en `datos/data/library.db`, la configuración en `datos/config/config.json`, las portadas en `datos/cache/covers` y los audios en `musica/`. Las carpetas son relativas al directorio de Spozone. El primer perfil contiene enlaces simbólicos a los directorios originales. Los demás usan `perfiles/<nombre>/datos` y `perfiles/<nombre>/musica`. El archivo `perfil-activo` guarda la selección actual. Para hacer una copia de seguridad, cierra Spozone desde la bandeja y conserva esas carpetas y el archivo de selección.

## Pruebas

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
python3 -B tests/sources.py
cargo test --locked -- --ignored --skip public_album_import
```

Las pruebas locales usan Python 3, FFmpeg y MPV con salida de audio nula. Para comprobar los menús y el desplazamiento de letras, inicia gtk4-broadwayd y ejecuta la prueba `lyrics_and_menus` con `GDK_BACKEND=broadway` y `BROADWAY_DISPLAY` apuntando a la sesión de prueba. La prueba siguiente consulta Spotify y Deezer, importa un álbum público en memoria y comprueba el resultado sin modificar la biblioteca personal.

```bash
cargo test --locked public_album_import -- --ignored --nocapture
```

Para probar el ejecutable optimizado en una sesión de escritorio aislada, ejecuta `python3 tests/playback.py`. Requiere `gtk4-broadwayd`, `dbus-run-session`, `playerctl`, `gdbus` y `mpv`. La prueba usa una pista silenciosa de cinco segundos y comprueba la pausa, el salto al segundo dos, la repetición, la detención y diez cambios rápidos.

### Comprobar el uso de memoria

Con `SPOZONE_RAM_TEST=1 python3 tests/playback.py` se registran la memoria residente y la anónima del proceso de Spozone cada 20 cambios de pista hasta llegar a 220. Los procesos auxiliares, como MPV, quedan fuera de la medición. La prueba predeterminada usa el renderizador de Broadway. Para probar Cairo en el escritorio, usa `SPOZONE_TEST_WAYLAND=1 SPOZONE_RAM_TEST=1 python3 tests/playback.py`. Aparecerá una ventana temporal con una pista silenciosa.
