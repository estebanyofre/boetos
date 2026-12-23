"""Prueba nativa de la ventana de workflows (TK #57, solo Windows).

Lanza `target/debug/boetos.exe` con datos aislados (BOETOS_DATA_DIR temporal) y CDP al WebView2,
abre la ventana con el botón del panel, comprueba que carga su lista y que cerrarla la oculta
sin destruirla (reabrirla es inmediato). Requiere `npm run build` previo. Cierra cualquier otra
instancia de Boetos abierta. Uso, desde la raíz:  python -I tests/e2e/native_workflows.py
"""
import ctypes
import os
import socket
import subprocess
import sys
import tempfile
import urllib.request
import time
from ctypes import wintypes
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))  # `python -I` no agrega el directorio del script
from native_flow import build_exe  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
EXE = ROOT / "target" / "debug" / "boetos.exe"
user32 = ctypes.windll.user32


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def workflows_hwnd(pid: int):
    """La ventana de workflows del proceso, por su título."""
    found = []
    enum_proc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

    def on_window(hwnd, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid:
            title = ctypes.create_unicode_buffer(256)
            user32.GetWindowTextW(hwnd, title, 256)
            if "Workflows" in title.value:
                found.append(hwnd)
        return True

    user32.EnumWindows(enum_proc(on_window), 0)
    return found[0] if found else None


def published(port, suffix) -> bool:
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=1) as reply:
            return suffix.encode() in reply.read()
    except OSError:
        return False


def wait_for(predicate, seconds, what):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.25)
    raise SystemExit(f"FALLA: {what}")


def find_page(browser, suffix, seconds=60):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        for context in browser.contexts:
            for page in context.pages:
                if page.url.endswith(suffix):
                    return page
        # La espera tiene que pasar por Playwright: con `time.sleep` no procesa eventos y una
        # página que aparece después de conectar nunca llega a `context.pages`.
        pages = [page for context in browser.contexts for page in context.pages]
        if pages:
            pages[0].wait_for_timeout(500)
        else:
            time.sleep(0.5)
    found = [page.url for context in browser.contexts for page in context.pages]
    raise SystemExit(f"FALLA: no apareció la página {suffix}; páginas={found}")


def main() -> int:
    build_exe()
    subprocess.run(["taskkill", "/F", "/IM", "boetos.exe"], capture_output=True)
    data = Path(tempfile.mkdtemp(prefix="boetos-wf-native-"))
    port = free_port()
    env = {**os.environ, "BOETOS_DATA_DIR": str(data),
           "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": f"--remote-debugging-port={port}"}
    proc = subprocess.Popen([str(EXE)], cwd=ROOT, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        # Se espera a que el WebView2 publique el panel antes de conectar: conectar sobre bout:blank
        # (arranque en frío tras matar otra instancia) deja al panel invisible para Playwright.
        for _ in range(240):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=1) as reply:
                    if b"panel.html" in reply.read():
                        break
            except OSError:
                pass
            time.sleep(0.5)
        else:
            raise SystemExit("FALLA: el panel no apareció en el puerto de depuración")
        with sync_playwright() as playwright:
            for _ in range(120):
                try:
                    browser = playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{port}")
                    break
                except Exception:
                    time.sleep(0.5)
            else:
                raise SystemExit("FALLA: no se pudo conectar por CDP")
            panel = find_page(browser, "panel.html")
            button = panel.get_by_test_id("panel:workflows")
            expect(button).to_be_attached(timeout=120_000)
            button.dispatch_event("click")
            # Una ventana creada después de conectar no entra a las páginas de esta conexión: se espera a que el
            # WebView2 la publique y se conecta de nuevo para enumerarla.
            wait_for(lambda: published(port, "workflows.html"), 30, "WebView2 no publicó workflows.html")
            fresh = playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{port}")
            page = find_page(fresh, "workflows.html")
            expect(page.get_by_test_id("wf:list")).to_be_visible(timeout=20_000)
            expect(page.locator(".wf-top")).to_contain_text("Workflows")
            # TK #61: la capability de la ventana tiene que estar incluida o
            # workflow_manage se rechaza y la lista nunca carga de verdad.
            expect(page.get_by_test_id("wf:win-min")).to_be_visible()
            expect(page.get_by_test_id("wf:win-max")).to_be_visible()
            expect(page.get_by_test_id("wf:win-close")).to_be_visible()
            expect(page.get_by_test_id("wf:error")).to_have_count(0, timeout=20_000)
            expect(page.get_by_test_id("wf:split-left")).to_be_visible()
            # Hay una sola ventana y es visible.
            wait_for(lambda: workflows_hwnd(proc.pid) and user32.IsWindowVisible(workflows_hwnd(proc.pid)), 10,
                     "la ventana de workflows no quedó visible")
            hwnd = workflows_hwnd(proc.pid)
            # Cerrar la oculta (WM_CLOSE), no la destruye.
            user32.PostMessageW(hwnd, 0x0010, 0, 0)
            wait_for(lambda: not user32.IsWindowVisible(hwnd), 10, "cerrar no ocultó la ventana")
            assert workflows_hwnd(proc.pid) == hwnd, "la ventana se destruyó en vez de ocultarse"
            # Reabrir trae la misma ventana al frente.
            panel.get_by_test_id("panel:workflows").dispatch_event("click")
            wait_for(lambda: user32.IsWindowVisible(hwnd), 10, "reabrir no mostró la ventana")
            assert workflows_hwnd(proc.pid) == hwnd, "reabrir creó una segunda ventana"
            # Con el tamaño que dejó la persona, la geometría se guarda al cerrar.
            user32.PostMessageW(hwnd, 0x0010, 0, 0)
            wait_for(lambda: (data / "workflows-window.json").exists(), 10, "no se guardó workflows-window.json")
        print("ok: la ventana de workflows abre, carga su lista, se oculta al cerrar, se reabre y recuerda su geometría")
        return 0
    except BaseException:
        log = data / "logs" / "boetos.log"
        if log.exists():
            print("--- boetos.log (final) ---")
            print("".join(log.read_text("utf-8", errors="replace").splitlines(True)[-15:]).encode("ascii", "replace").decode())
        raise
    finally:
        proc.kill()


if __name__ == "__main__":
    sys.exit(main())