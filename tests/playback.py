"""Exercise the release binary with private settings, D-Bus, display and silent audio."""

import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import wave

BINARY = Path(__file__).resolve().parents[1] / "target/release/spozone"
BUS = """<busconfig>
  <type>session</type><listen>unix:tmpdir=/tmp</listen>
  <policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>"""


def seed(root):
    audio = root / "silent.wav"
    with wave.open(str(audio), "wb") as stream:
        stream.setparams((1, 2, 44100, 0, "NONE", ""))
        stream.writeframes(bytes(44100 * 2 * 5))

    settings = root / "datos/config"
    data = root / "datos/data"
    for directory in (settings, data, root / "runtime", root / "bin"):
        directory.mkdir(mode=0o700, parents=True)
    track = dict(id="sample", title="Prueba", artist="Local", artist_id="", album="",
                 album_id="", duration_secs=5, cover_small="", cover_large="")
    config = dict(last_track=track, autoplay=False, repeat="One", volume=0, discord_rpc=False)
    (settings / "config.json").write_text(json.dumps(config))
    with sqlite3.connect(data / "library.db") as db:
        db.execute("CREATE TABLE cache_migrations(name TEXT PRIMARY KEY)")
        db.execute("INSERT INTO cache_migrations VALUES ('audio_v2')")
        db.execute("CREATE TABLE stream_cache(track_id TEXT PRIMARY KEY, url TEXT, expires_at INTEGER)")
        db.execute("INSERT INTO stream_cache VALUES (?, ?, ?)",
                   (track["id"], str(audio), int(time.time()) + 900))
    wrapper = root / "bin/mpv"
    wrapper.write_text('#!/bin/sh\nexec "$TEST_MPV" "$@" --ao=null\n')
    wrapper.chmod(0o700)
    (root / "bus.conf").write_text(BUS)


def player(*args, quiet=False):
    return subprocess.check_output(
        ["playerctl", "-p", "spozone", *args], text=True, timeout=3,
        stderr=subprocess.DEVNULL if quiet else None,
    ).strip()


def eventually(condition, description, timeout=5):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            if condition():
                return
        except subprocess.CalledProcessError:
            pass
        time.sleep(0.1)
    raise AssertionError(description)


def exercise():
    display = None if os.getenv("SPOZONE_TEST_WAYLAND") == "1" else subprocess.Popen(["gtk4-broadwayd", "-a", "127.0.0.1", ":73"])
    app = None
    try:
        time.sleep(0.5)
        if display and display.poll() is not None:
            raise RuntimeError("No se pudo iniciar GTK Broadway")
        app = subprocess.Popen([os.environ["SPOZONE_TEST_EXE"]])
        eventually(lambda: player("metadata", "title", quiet=True) == "Prueba", "Restaurar pista", 10)
        player("play")
        eventually(lambda: player("status") == "Playing", "Reproducir")
        player("pause")
        eventually(lambda: player("status") == "Paused", "Pausar")
        player("position", "2")
        eventually(lambda: abs(float(player("position")) - 2) < 0.35, "Buscar en pausa")
        player("play")
        time.sleep(4)
        eventually(lambda: player("status") == "Playing" and
                   0 < float(player("position")) < 3, "Repetir la pista")
        player("stop")
        time.sleep(0.4)
        eventually(lambda: player("status") == "Stopped", "Detener")
        player("play")
        eventually(lambda: player("status") == "Playing", "Reanudar")
        player("loop", "Playlist")
        if os.getenv("SPOZONE_RAM_TEST") == "1":
            for batch in range(11):
                for _ in range(20):
                    player("next")
                    time.sleep(0.05)
                time.sleep(0.35)
                eventually(lambda: player("status") == "Playing", "Continuar tras cambiar de pista")
                status = Path(f"/proc/{app.pid}/status").read_text().splitlines()
                rss = next(int(line.split()[1]) for line in status if line.startswith("VmRSS:"))
                anon = next(int(line.split()[1]) for line in status if line.startswith("RssAnon:"))
                print(f"{(batch + 1) * 20} cambios · RSS {rss / 1024:.2f} MiB · anónima {anon / 1024:.2f} MiB", flush=True)
        for _ in range(10):
            player("next")
        time.sleep(0.7)
        eventually(lambda: player("status") == "Playing" and
                   0 < float(player("position")) < 3, "Cambiar de pista rápidamente")
        subprocess.run(["gdbus", "call", "--session", "--dest", "org.mpris.MediaPlayer2.spozone",
                        "--object-path", "/org/mpris/MediaPlayer2",
                        "--method", "org.mpris.MediaPlayer2.Quit"], check=True, timeout=5)
        if app.wait(timeout=5) != 0:
            raise RuntimeError("Error al cerrar Spozone")
        print("Prueba de reproducción completada")
    finally:
        for process in (app, display):
            if process and process.poll() is None:
                process.terminate()
                process.wait(timeout=5)


def main():
    if not BINARY.is_file():
        raise SystemExit("Compila primero con cargo build --release --locked")
    for command in ("gtk4-broadwayd", "dbus-run-session", "playerctl", "gdbus", "mpv"):
        if not shutil.which(command):
            raise SystemExit(f"Falta {command}")
    with tempfile.TemporaryDirectory(prefix="spozone-test-") as directory:
        root = Path(directory)
        seed(root)
        binary = root / "target/release/spozone"
        binary.parent.mkdir(parents=True)
        shutil.copy2(BINARY, binary)
        env = dict(os.environ, SPOZONE_TEST_EXE=str(binary), XDG_DATA_HOME=str(root / "data"), XDG_CONFIG_HOME=str(root / "config"),
                   XDG_RUNTIME_DIR=str(root / "runtime"), XDG_CACHE_HOME=str(root / "cache"),
                   GDK_BACKEND="broadway", BROADWAY_DISPLAY=":73", GTK_A11Y="none",
                   TEST_MPV=shutil.which("mpv"), PATH=f"{root}/bin:{os.environ['PATH']}",
                   HTTPS_PROXY="http://127.0.0.1:1", https_proxy="http://127.0.0.1:1",
                   NO_PROXY="", no_proxy="")
        if os.getenv("SPOZONE_TEST_WAYLAND") == "1":
            socket = Path(os.environ["XDG_RUNTIME_DIR"]) / os.environ["WAYLAND_DISPLAY"]
            env.update(GDK_BACKEND="wayland", WAYLAND_DISPLAY=str(socket), GSK_RENDERER="cairo")
        else:
            # Usar el renderizador de Broadway sin un navegador que consuma los fotogramas.
            env["GSK_RENDERER"] = "broadway"
        subprocess.run(["dbus-run-session", f"--config-file={root}/bus.conf", "--",
                        sys.executable, __file__, "--session"], env=env, check=True, timeout=120)


if __name__ == "__main__":
    if sys.argv[1:] == ["--session"] and "TEST_MPV" in os.environ:
        exercise()
    else:
        main()
