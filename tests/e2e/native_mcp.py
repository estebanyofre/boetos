"""Prueba nativa del aislamiento de servidores MCP (TK #145, solo Windows).

Lanza `target/debug/boetos.exe` con datos aislados (BOETOS_DATA_DIR temporal) y CDP al WebView2, y
maneja de verdad Ajustes › Servidores MCP. Da de alta un servidor local (Node con un servidor de
prueba), que queda aislado por defecto, y comprueba que, hasta que se le permita, no puede leer ni
su propio script; que al permitirle la carpeta descubre herramientas; que el permiso aparece y
desaparece del disco; y que darlo de baja borra su carpeta y su contenedor. Sin red ni claves.

Con `--with-downloads` agrega además, con internet, un servidor real instalado con `uvx`, comprueba
que descubre sus herramientas y lo da de baja.

Requiere `npm run build` previo. Cierra cualquier otra instancia de Boetos abierta.
Uso, desde la raíz:  python -I tests/e2e/native_mcp.py [--with-downloads]
"""
import ctypes
import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request
import winreg
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))  # `python -I` no agrega el directorio del script
from native_flow import build_exe, stop_instance  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
EXE = ROOT / "target" / "debug" / "boetos.exe"
FIXTURE = ROOT / "crates" / "boetos-tasks" / "tests" / "mcp_fixture.cjs"
MAPPINGS = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppContainer\Mappings"
ISOLATED = re.compile("Aislado|Isolated")
CHECKS: list[str] = []


def check(name: str) -> None:
    CHECKS.append(name)
    print(f"[PASS] {name}", flush=True)


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def container_aces(path: Path) -> int:
    """Entradas de contenedores (`S-1-15-2-…`) en los permisos de `path`."""
    out = subprocess.run(["icacls", str(path)], capture_output=True, text=True, errors="replace", check=False)
    return out.stdout.count("S-1-15-2-")


def registered(item: str) -> bool:
    """Si Windows todavía conoce el contenedor de ese servidor."""
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, MAPPINGS) as mappings:
        index = 0
        while True:
            try:
                sub = winreg.EnumKey(mappings, index)
            except OSError:
                return False
            index += 1
            try:
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, MAPPINGS + "\\" + sub) as key:
                    moniker = winreg.QueryValueEx(key, "Moniker")[0]
            except OSError:
                continue
            if str(moniker).lower() == f"boetos.mcp.{item}".lower():
                return True


def forget_profile(item: str) -> None:
    """Si la prueba corta a la mitad: la misma API que usa la app para dar de baja el contenedor."""
    ctypes.windll.userenv.DeleteAppContainerProfile(f"Boetos.Mcp.{item}")


def stored_server(data: Path) -> tuple[str, dict]:
    """El único servidor guardado en la base real: su id y su definición."""
    database = data / "tasks.sqlite3"
    deadline = time.monotonic() + 10.0
    last_error: Exception | None = None
    while time.monotonic() < deadline:
        try:
            connection = sqlite3.connect(f"file:{database}?mode=ro", uri=True, timeout=2.0)
            try:
                rows = connection.execute(
                    "SELECT c.id, s.definition FROM catalog_item c JOIN mcp_server s ON s.item_id=c.id"
                ).fetchall()
                assert len(rows) == 1, f"se esperaba un solo servidor; guardados={rows}"
                return rows[0][0], json.loads(rows[0][1])
            finally:
                connection.close()
        except sqlite3.Error as error:  # base ocupada o a medio escribir: reintentar
            last_error = error
            time.sleep(0.5)
    raise AssertionError(f"FALLA: no se pudo leer {database}: {last_error}")


def wait_for(predicate, seconds, what: str) -> None:
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.25)
    raise AssertionError(f"FALLA: {what}")


def find_page(browser, suffix: str, seconds: int = 60):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        for context in browser.contexts:
            for page in context.pages:
                if page.url.endswith(suffix):
                    return page
        # La espera tiene que pasar por Playwright: con `time.sleep` no procesa eventos.
        pages = [page for context in browser.contexts for page in context.pages]
        if pages:
            pages[0].wait_for_timeout(500)
        else:
            time.sleep(0.5)
    raise AssertionError(f"FALLA: no apareció la página {suffix}")


def open_mcp(page) -> None:
    gear = page.get_by_test_id("panel:tab-settings")
    expect(gear).to_be_attached(timeout=120_000)
    if gear.get_attribute("aria-pressed") != "true":
        gear.click()
    page.get_by_test_id("settings-tab-mcp").click()
    expect(page.get_by_test_id("mcp-add")).to_be_visible()


def add(page, name: str, command: Path, args: str) -> None:
    """Alta desde el panel: queda aislado por defecto, con internet y sin carpetas."""
    page.get_by_test_id("mcp-add").click()
    page.get_by_test_id("mcp-name").fill(name)
    page.get_by_test_id("mcp-version").fill("1.0")
    page.get_by_test_id("mcp-path").fill(str(command))
    page.get_by_test_id("mcp-args").fill(args)
    expect(page.get_by_test_id("mcp-isolated")).to_be_checked()
    expect(page.get_by_test_id("mcp-network")).to_be_checked()
    page.get_by_test_id("mcp-save").click()
    expect(page.get_by_test_id("mcp-discover")).to_be_enabled()


def discover(page) -> None:
    page.get_by_test_id("mcp-discover").click()
    page.get_by_test_id("mcp-confirm").click()


def remove(page) -> None:
    page.get_by_test_id("mcp-remove").click()
    page.get_by_test_id("mcp-confirm").click()
    expect(page.get_by_test_id("mcp-discover")).to_have_count(0)


def run(panel, data: Path, own: Path, shots: Path, node: str, uvx: str | None) -> None:
    isolation = panel.get_by_test_id("mcp-isolation")

    # (a) Un servidor nuevo queda aislado y, sin su carpeta, no puede leer ni su script.
    add(panel, "Eco nativo", Path(node), f"{own / FIXTURE.name}\nok")
    item, definition = stored_server(data)
    assert definition.get("sandbox") == {"network": True}, f"el alta no quedó aislada: {definition}"
    expect(isolation.locator("summary")).to_have_text(ISOLATED)
    check("alta aislada por defecto, con internet y sin carpetas")
    discover(panel)
    expect(panel.get_by_role("alert")).to_contain_text(re.compile("aislado|isolated"), timeout=60_000)
    assert registered(item), "el contenedor no se registró al arrancar"
    assert (data / "mcp" / item).is_dir(), "no se creó la carpeta propia al arrancar"
    check(f"sin carpetas permitidas no lee ni su script; el aviso lo dice y quedó su contenedor (Boetos.Mcp.{item[:8]}…)")

    # (b) Al permitirle la carpeta descubre herramientas, y el permiso está en el disco.
    isolation.locator("summary").click()
    panel.get_by_test_id("mcp-folder-add").click()
    panel.get_by_test_id("mcp-folder-0").fill(str(own))
    panel.get_by_test_id("mcp-isolation-save").click()
    expect(panel.get_by_test_id("mcp-folder-0")).to_have_value(str(own))
    wait_for(lambda: container_aces(own) == 1 and container_aces(own / FIXTURE.name) == 1, 15,
             "permitir la carpeta no dejó el permiso en el disco")
    discover(panel)
    expect(panel.get_by_test_id("mcp-enable")).to_be_visible(timeout=90_000)
    check("con la carpeta permitida descubre herramientas, y el permiso llegó a la carpeta y a su script")
    panel.screenshot(path=str(shots / "a-aislado-con-carpeta.png"))

    # (c) Quitar la carpeta retira el permiso, también de lo que está adentro.
    panel.get_by_test_id("mcp-folder-remove-0").click()
    panel.get_by_test_id("mcp-isolation-save").click()
    expect(panel.get_by_test_id("mcp-folder-0")).to_have_count(0)
    wait_for(lambda: container_aces(own) == 0 and container_aces(own / FIXTURE.name) == 0, 15,
             "quitar la carpeta no retiró el permiso del disco")
    check("quitar la carpeta retira el permiso de la carpeta y de su script")

    # (d) La baja borra la carpeta propia y el contenedor.
    remove(panel)
    wait_for(lambda: not (data / "mcp" / item).exists() and not registered(item), 15,
             "dar de baja no borró la carpeta o el contenedor")
    check("dar de baja borra la carpeta propia y el contenedor")

    if uvx:
        # (e) Con internet: un servidor real instalado con `uvx`.
        add(panel, "Tiempo", Path(uvx), "mcp-server-time")
        item, _ = stored_server(data)
        discover(panel)
        expect(panel.get_by_test_id("mcp-enable")).to_be_visible(timeout=240_000)
        panel.screenshot(path=str(shots / "b-uvx-real.png"))
        check(f"uvx real instala y lista sus herramientas aislado (Boetos.Mcp.{item[:8]}…)")
        remove(panel)
        wait_for(lambda: not registered(item), 15, "dar de baja el uvx no borró el contenedor")
        check("dar de baja el uvx borra su contenedor")


def main() -> int:
    for stream in (sys.stdout, sys.stderr):
        if stream is not None and hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    with_downloads = "--with-downloads" in sys.argv[1:]
    node = shutil.which("node")
    if not node:
        print("FALLA: no hay Node en el PATH")
        return 2
    uvx = shutil.which("uvx")
    if with_downloads and not uvx:
        print("FALLA: pediste --with-downloads y no hay uvx en el PATH")
        return 2
    if not (ROOT / "dist" / "panel.html").exists():
        print("falta dist/: corré `npm run build` antes de la prueba nativa.")
        return 2

    build_exe()
    subprocess.run(["taskkill", "/F", "/IM", "boetos.exe"], capture_output=True, check=False)
    base = Path(tempfile.mkdtemp(prefix="boetos-mcp-native-"))
    data, own, shots = base / "datos", base / "servidor", base / "capturas"
    for folder in (data, own, shots):
        folder.mkdir()
    # El servidor de prueba vive fuera de la carpeta de datos: adentro no se le puede permitir.
    shutil.copy(FIXTURE, own / FIXTURE.name)
    port = free_port()
    env = {**os.environ, "BOETOS_DATA_DIR": str(data),
           "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": f"--remote-debugging-port={port}"}
    proc = subprocess.Popen([str(EXE)], cwd=ROOT, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
    code = 1
    try:
        # Se espera a que el WebView2 publique el panel antes de conectar: conectar sobre about:blank
        # deja al panel invisible para Playwright.
        for _ in range(240):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=1) as reply:
                    if b"panel.html" in reply.read():
                        break
            except OSError:
                pass
            time.sleep(0.5)
        else:
            raise AssertionError("FALLA: el panel no apareció en el puerto de depuración")
        with sync_playwright() as playwright:
            for _ in range(120):
                try:
                    browser = playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{port}")
                    break
                except Exception:  # noqa: BLE001
                    time.sleep(0.5)
            else:
                raise AssertionError("FALLA: no se pudo conectar por CDP")
            panel = find_page(browser, "panel.html")
            open_mcp(panel)
            run(panel, data, own, shots, node, uvx if with_downloads else None)
            browser.close()
        print(f"ok; {len(CHECKS)} comprobaciones; capturas en {shots}")
        code = 0
    except Exception as error:  # noqa: BLE001 (cualquier fallo del paso queda registrado)
        print(f"{type(error).__name__}: {error}")
    finally:
        # Si algo cortó a la mitad, no queda ningún contenedor de esta prueba.
        if (data / "mcp").is_dir():
            for path in (data / "mcp").iterdir():
                if path.is_dir():
                    forget_profile(path.name)
        stop_instance(proc, port)
    return code


if __name__ == "__main__":
    raise SystemExit(main())
