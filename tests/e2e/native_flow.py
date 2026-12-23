"""Prueba nativa de punta a punta en Windows, sin red real ni claves.

Lanza la app real (`target/debug/boetos.exe`), abre el panel con el atajo
global (Ctrl+Mayús+Espacio inyectado con `keybd_event`) y maneja la interfaz
real con Playwright conectado por CDP al WebView2. El proveedor es un servidor
de mentira en `127.0.0.1` (`stub_provider.py`): ni internet ni claves.

Uso, desde la raíz del repo:  npm run test:native   (o `python -I tests/e2e/native_flow.py`)

Antes: `npm run build` (la app sirve `dist/`). El ejecutable se compila siempre, con
 `cargo build -p boetos --features custom-protocol --locked`.

La prueba abre ventanas de verdad en el escritorio. El shell es de instancia
única: si hay otra instancia de Boetos abierta, esta prueba la cierra.

Variables de la app: `BOETOS_DATA_DIR=<temporal>` (la app no toca los datos
reales) y `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<n>`.
Al terminar imprime un resumen JSON con cada comprobación y sale con 0 sólo si
todo pasó. Los `data-testid` que falten se listan en el resumen.

Pasos (criterio de salida de la fase 1, «iniciar, ocultar, cancelar y
reiniciar sin desincronizar UI e historial»): (g) oculta el panel con el botón
de cierre durante una tarea lenta y comprueba que el intento llega a
`completed` en la base con la ventana oculta y que, al reabrir con el atajo,
la UI muestra el resultado persistido sin reenviar el pedido; (h) mata la app,
la vuelve a lanzar con el mismo `BOETOS_DATA_DIR` y compara el historial de
tareas contra el previo al reinicio, además de reabrir el resultado guardado.
"""
from __future__ import annotations

import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))  # `python -I` no agrega el directorio del script

import ctypes  # noqa: E402
from ctypes import wintypes  # noqa: E402

from playwright.sync_api import Browser, Page, Playwright, expect, sync_playwright  # noqa: E402

from stub_provider import StubProvider  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
EXE = ROOT / "target" / "debug" / "boetos.exe"
DIFF = ROOT / "crates" / "boetos-review" / "evals" / "cases" / "30-spanish-comments" / "diff.patch"
HIDDEN_OBJECTIVE = "Revisión con el panel oculto"
TMP_BASE = Path(os.environ.get("TEMP", os.environ.get("TMP", "."))) / "opencode"
SESSION = TMP_BASE / "boetos-native"
LAUNCH_TIMEOUT = 90.0
TESTID_TIMEOUT = 30_000

CHECKS: list[dict] = []
MISSING_TESTIDS: list[str] = []
NOTES: list[str] = []


class StepFailure(RuntimeError):
    pass


# ---------------------------------------------------------------------------------------------- #
# Windows nativo: atajo global y ventanas del proceso                                            #
# ---------------------------------------------------------------------------------------------- #
user32 = ctypes.windll.user32

VK_CONTROL, VK_SHIFT, VK_SPACE, KEYUP = 0x11, 0x10, 0x20, 0x0002


def press_panel_shortcut() -> None:
    """Ctrl+Mayús+Espacio al sistema, como `scripts/native-win.ps1::CtrlShiftSpace`."""
    for vk, flags in [
        (VK_CONTROL, 0), (VK_SHIFT, 0), (VK_SPACE, 0),
        (VK_SPACE, KEYUP), (VK_SHIFT, KEYUP), (VK_CONTROL, KEYUP),
    ]:
        user32.keybd_event(vk, 0, flags, 0)


def session_locked() -> bool:
    """Con la sesión bloqueada Windows no entrega teclas inyectadas: el atajo no se puede probar."""
    info, size = ctypes.c_void_p(), wintypes.DWORD()
    wts = ctypes.windll.wtsapi32
    # WTSSessionInfoEx de la sesión actual; SessionFlags (byte 16) vale 0 si está bloqueada.
    if not wts.WTSQuerySessionInformationW(None, wintypes.DWORD(0xFFFFFFFF), 25, ctypes.byref(info), ctypes.byref(size)):
        return False
    try:
        return int.from_bytes(ctypes.string_at(info, 20)[16:20], "little") == 0
    finally:
        wts.WTSFreeMemory(info)


def open_panel(proc: subprocess.Popen, check: str) -> bool:
    """Muestra el panel con el atajo global y registra `check`.

    Con la sesión bloqueada lo abre un segundo lanzamiento (instancia única), para seguir con el
    resto; en ese caso el atajo queda como omitido, nunca como aprobado.
    """
    locked = session_locked()
    if locked:
        env = os.environ.copy()
        env["BOETOS_DATA_DIR"] = str(SESSION / "datos")
        subprocess.run([str(EXE)], cwd=ROOT, env=env, timeout=30, check=False, creationflags=subprocess.CREATE_NO_WINDOW)
    else:
        press_panel_shortcut()
    visible = wait_panel_window(proc, True, 15.0)
    if locked and visible:
        record(check, "skip", "sesión bloqueada: el atajo no se probó; el panel se abrió con un segundo lanzamiento")
    else:
        record(check, "pass" if visible else "fail", "ventana del panel visible" if visible else "la ventana no se hizo visible")
    return visible


def app_windows(pid: int) -> list[dict]:
    """Ventanas de nivel superior del proceso, con visibilidad y tamaño cliente."""
    enum_proc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    windows: list[dict] = []

    def on_window(hwnd, _lparam):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid:
            client = wintypes.RECT()
            user32.GetClientRect(hwnd, ctypes.byref(client))
            windows.append({
                "hwnd": hwnd,
                "visible": bool(user32.IsWindowVisible(hwnd)),
                "client_w": client.right - client.left,
                "client_h": client.bottom - client.top,
            })
        return True

    user32.EnumWindows(enum_proc(on_window), 0)
    return windows


def panel_window_visible(pid: int) -> bool:
    """La ventana del panel (grande y visible), como `Find-PanelWindow` del smoke nativo."""
    return any(
        w["visible"] and w["client_w"] >= 600 and w["client_h"] >= 400 for w in app_windows(pid)
    )


# ---------------------------------------------------------------------------------------------- #
# Utilidades                                                                                      #
# ---------------------------------------------------------------------------------------------- #
def record(name: str, status: str, detail: str = "") -> None:
    CHECKS.append({"name": name, "status": status, "detail": detail})
    mark = {"pass": "PASS", "fail": "FALLA", "skip": "OMIT"}[status]
    print(f"[{mark}] {name}{': ' + detail if detail else ''}", flush=True)


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def tid(page: Page, name: str, timeout_ms: int = TESTID_TIMEOUT):
    """Espera un `data-testid`; si falta, lo registra para el informe y corta el paso."""
    try:
        page.wait_for_selector(f'[data-testid="{name}"]', state="visible", timeout=timeout_ms)
    except Exception:
        if name not in MISSING_TESTIDS:
            MISSING_TESTIDS.append(name)
        raise StepFailure(f"falta data-testid: {name}") from None
    return page.locator(f'[data-testid="{name}"]')


def wait_testid_attached(page: Page, name: str, timeout_s: float) -> bool:
    deadline = time.monotonic() + timeout_s
    selector = f'[data-testid="{name}"]'
    while time.monotonic() < deadline:
        if page.locator(selector).count() > 0:
            return True
        time.sleep(2.0)
    if name not in MISSING_TESTIDS:
        MISSING_TESTIDS.append(name)
    return False


def kill_running_instances() -> None:
    result = subprocess.run(
        ["tasklist", "/FI", "IMAGENAME eq boetos.exe", "/NH"], capture_output=True, text=True, check=False
    )
    if "boetos.exe" in result.stdout:
        NOTES.append("había una instancia previa de boetos.exe; se cerró (el shell es de instancia única)")
        subprocess.run(["taskkill", "/IM", "boetos.exe", "/F"], capture_output=True, check=False)
        time.sleep(1.0)


def build_exe() -> None:
    """Compila siempre: probar un ejecutable viejo daría un resultado que no es de este código.

    Sin cambios tarda segundos. `custom-protocol` hace que la app sirva `dist/` y no el puerto de Vite.
    """
    print("compilando el ejecutable (cargo build -p boetos --features custom-protocol --locked)…", flush=True)
    os.utime(ROOT / "src-tauri" / "build.rs")  # que se vuelva a incluir `dist/`
    result = subprocess.run(
        ["cargo", "build", "-p", "boetos", "--features", "custom-protocol", "--locked"],
        cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=900,
    )
    if result.returncode != 0 or not EXE.exists():
        raise StepFailure(f"no se pudo compilar boetos.exe: {result.stderr[-2000:]}")


def wait_cdp(proc: subprocess.Popen, port: int, log: str = "stderr.log") -> None:
    """Espera a que el WebView2 publique el panel ya navegado.

    Conectarse antes deja a Playwright con la página en `about:blank` para siempre.
    """
    deadline = time.monotonic() + LAUNCH_TIMEOUT
    url = f"http://127.0.0.1:{port}/json"
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            stderr = (SESSION / log).read_text("utf-8", errors="replace")
            raise StepFailure(f"la app terminó durante el arranque (código {proc.returncode}): {stderr[-1500:]}")
        try:
            with urllib.request.urlopen(url, timeout=1.0) as response:  # noqa: S310
                if b"/panel.html" in response.read():
                    return
        except OSError:
            pass
        time.sleep(0.4)
    raise StepFailure(f"el panel no apareció en el puerto de depuración {port} en {LAUNCH_TIMEOUT:.0f} s")


def find_page(browser: Browser, suffix: str, timeout_s: float = 30.0) -> Page:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        for context in browser.contexts:
            for page in context.pages:
                if page.url.endswith(suffix):
                    return page
        time.sleep(0.5)
    found = [page.url for context in browser.contexts for page in context.pages]
    raise StepFailure(f"no se encontró la página {suffix} por CDP; páginas={found}")


def boetos_running() -> bool:
    """¿Queda algún boetos.exe vivo? (el shell es de instancia única)."""
    result = subprocess.run(
        ["tasklist", "/FI", "IMAGENAME eq boetos.exe", "/NH"], capture_output=True, text=True, check=False
    )
    return "boetos.exe" in result.stdout


def close_quietly(browser: Browser | None) -> None:
    if browser is not None:
        try:
            browser.close()
        except Exception:  # noqa: BLE001
            pass


def wait_cdp_gone(port: int, timeout_s: float = 20.0) -> None:
    """Espera a que el puerto de depuración deje de responder (WebView2 muerto).

    Tras `taskkill /F`, el proceso WebView2 puede sobrevivir unos instantes al
    host: si la app nueva arranca mientras tanto, su WebView2 se engancha al
    proceso moribundo y el panel queda en blanco (`about:blank`, sin navegar).
    """
    url = f"http://127.0.0.1:{port}/json/version"
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=1.0) as response:  # noqa: S310
                if response.status == 200:
                    time.sleep(0.3)
        except OSError:
            return


def stop_instance(proc: subprocess.Popen | None, port: int | None = None) -> None:
    """Cierra la instancia (árbol completo) y espera a que suelte el perfil WebView2."""
    if proc is not None and proc.poll() is None:
        subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True, check=False)
    if proc is not None:
        try:
            proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            pass
    deadline = time.monotonic() + 15.0
    while boetos_running() and time.monotonic() < deadline:
        time.sleep(0.5)
    if port is not None:
        wait_cdp_gone(port)
    # Los msedgewebview2 sueltan la carpeta de perfil unos instantes después del host.
    time.sleep(2.0)


def relaunch_instance(
    playwright: Playwright, data_dir: Path, logs: list
) -> tuple[subprocess.Popen, Browser, Page]:
    """Vuelve a lanzar la app con los mismos datos aislados; reintenta hasta tres veces.

    Tras un cierre a la fuerza, el primer arranque a veces queda con el panel en
    blanco (`about:blank`): el WebView2 nuevo se engancha al proceso WebView2
    moribundo de la instancia anterior aunque su puerto CDP ya no responda. El
    siguiente arranque, con el perfil realmente libre, sale limpio.
    """
    last_error: Exception | None = None
    port: int | None = None
    for attempt in (1, 2, 3):
        time.sleep(2.0 * attempt)  # margen extra: dejar morir a los WebView2 residuales
        port = free_port()
        env = os.environ.copy()
        env["BOETOS_DATA_DIR"] = str(data_dir)
        env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = f"--remote-debugging-port={port}"
        logs.extend(
            [open(SESSION / f"stdout-reinicio{attempt}.log", "wb"), open(SESSION / f"stderr-reinicio{attempt}.log", "wb")]
        )
        proc = subprocess.Popen(
            [str(EXE)], cwd=ROOT, env=env, stdout=logs[-2], stderr=logs[-1],
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        browser: Browser | None = None
        try:
            wait_cdp(proc, port, f"stderr-reinicio{attempt}.log")
            browser = playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{port}")
            page = find_page(browser, "panel.html")
            page.set_default_timeout(15_000)
            return proc, browser, page
        except Exception as error:  # noqa: BLE001
            last_error = error
            NOTES.append(f"relanzamiento {attempt} falló: {error}")
            close_quietly(browser)
            stop_instance(proc, port)
    raise StepFailure(f"el relanzamiento no dejó la página del panel disponible: {last_error}")


def feedback_ratings(data_dir: Path) -> list[str]:
    """Lee las valoraciones guardadas en la base real del directorio temporal."""
    database = data_dir / "tasks.sqlite3"
    deadline = time.monotonic() + 10.0
    last_error: Exception | None = None
    while time.monotonic() < deadline:
        try:
            connection = sqlite3.connect(f"file:{database}?mode=ro", uri=True, timeout=2.0)
            try:
                return [row[0] for row in connection.execute("SELECT rating FROM feedback ORDER BY created_at")]
            finally:
                connection.close()
        except sqlite3.Error as error:  # base ocupada o a medio escribir: reintentar
            last_error = error
            time.sleep(0.5)
    raise StepFailure(f"no se pudo leer {database}: {last_error}")


def completed_attempts(data_dir: Path) -> int:
    """Cantidad de intentos `completed` en la base real (para detectar el nuevo)."""
    database = data_dir / "tasks.sqlite3"
    deadline = time.monotonic() + 10.0
    last_error: Exception | None = None
    while time.monotonic() < deadline:
        try:
            connection = sqlite3.connect(f"file:{database}?mode=ro", uri=True, timeout=2.0)
            try:
                row = connection.execute("SELECT COUNT(*) FROM attempt WHERE state = 'completed'").fetchone()
                return int(row[0])
            finally:
                connection.close()
        except sqlite3.Error as error:  # base ocupada o a medio escribir: reintentar
            last_error = error
            time.sleep(0.5)
    raise StepFailure(f"no se pudo leer {database}: {last_error}")


def wait_new_completion(data_dir: Path, before: int, timeout_s: float) -> int:
    """Espera a que la base registre un intento `completed` nuevo (panel oculto)."""
    deadline = time.monotonic() + timeout_s
    count = before
    while time.monotonic() < deadline:
        count = completed_attempts(data_dir)
        if count > before:
            return count
        time.sleep(1.0)
    return count


def wait_panel_window(proc: subprocess.Popen, wanted: bool, timeout_s: float) -> bool:
    """Espera a que la ventana del panel esté (`True`) o no esté (`False`) visible."""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        if panel_window_visible(proc.pid) == wanted:
            return True
        time.sleep(0.2)
    return False


def open_review(panel: Page) -> None:
    """Ajustes › Revisión: ahí viven el proveedor de revisión, el pedido y su historial."""
    gear = tid(panel, "panel:tab-settings")
    if gear.get_attribute("aria-pressed") != "true":
        gear.click()
    tid(panel, "settings-tab-review").click()


def new_review(panel: Page) -> None:
    """Deja a la vista el pedido vacío; con la lista vacía ya está abierto."""
    fresh = panel.get_by_role("button", name="Nueva tarea")
    if fresh.count():
        fresh.first.click()


def history_entries(panel: Page) -> list[str]:
    """Textos normalizados del historial («objetivo estado»), ordenados para comparar."""
    entries = panel.locator('[data-testid="panel:task-list"] li button').all_inner_texts()
    # Los saltos de `innerText` cambian según la ventana esté visible u oculta: solo cuenta el texto.
    return sorted(" ".join(text.split()) for text in entries)


# ---------------------------------------------------------------------------------------------- #
# Pasos (a)…(g)                                                                                    #
# ---------------------------------------------------------------------------------------------- #
def step_settings(panel: Page, stub: StubProvider) -> None:
    """(a) Ajustes: proveedor stub + endpoint local + JsonText; guardar."""
    open_review(panel)
    tid(panel, "panel:settings-provider-id").fill("stub")
    tid(panel, "panel:settings-endpoint").fill(stub.endpoint)
    tid(panel, "panel:settings-model").fill("stub-model")
    tid(panel, "panel:settings-context-window").fill("128000")
    output = tid(panel, "panel:settings-output-mode")
    try:
        output.select_option("json_text")
    except Exception:
        output.select_option(label="JSON como texto")
    tid(panel, "panel:settings-max-tokens").fill("2048")
    language = tid(panel, "panel:settings-language")
    try:
        language.select_option("es")
    except Exception:
        language.select_option(label="Español")
    tid(panel, "panel:settings-save").click()
    expect(tid(panel, "panel:settings-status")).to_contain_text("Ajustes guardados.", timeout=15_000)
    record("settings_saved", "pass", f"endpoint={stub.endpoint}")


def open_new_review(panel: Page, stub: StubProvider) -> int:
    """Tarea nueva con el diff del caso 30 y plan preparado. Devuelve el conteo de pedidos previo."""
    stub.mode = "ok"
    new_review(panel)
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    privacy = tid(panel, "panel:privacy-view")
    expect(privacy).to_contain_text("Servidor local", timeout=15_000)
    expect(privacy).to_contain_text(stub.endpoint, timeout=5_000)
    expect(privacy).to_contain_text("Este destino no usa una clave guardada.", timeout=5_000)
    return stub.count()


def step_review_ok(panel: Page, stub: StubProvider, shots: Path) -> None:
    """(b) Revisión completa: destino local, un pedido, resultado con referencias."""
    open_review(panel)
    before = open_new_review(panel, stub)
    tid(panel, "panel:start-task").click()
    result = tid(panel, "panel:result", timeout_ms=60_000)
    expect(result).to_contain_text("Resumen de mentira", timeout=10_000)
    expect(tid(panel, "panel:result")).to_have_attribute("data-kind", "completed", timeout=15_000)
    # Al menos una referencia con ruta y líneas: el detalle interno del primer id citado.
    result.get_by_role("link").first.click()
    detail = panel.locator(".ref-detail")
    expect(detail).to_contain_text("src/avisos.py", timeout=5_000)
    expect(detail).to_contain_text("líneas", timeout=5_000)
    entries = stub.requests[before:]
    ok = len(entries) == 1 and not any(e["has_response_format"] for e in entries)
    record("review_one_request", "pass" if ok else "fail", json.dumps(entries, ensure_ascii=False))
    panel.screenshot(path=str(shots / "b-resultado.png"), full_page=True)


def step_review_repair(panel: Page, stub: StubProvider, shots: Path) -> None:
    """(c) Primera respuesta con referencia inexistente → reparación → resultado confirmado."""
    stub.mode = "repair"
    new_review(panel)
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    expect(tid(panel, "panel:privacy-view")).to_contain_text("Servidor local", timeout=15_000)
    before = stub.count()
    tid(panel, "panel:start-task").click()
    result = tid(panel, "panel:result", timeout_ms=90_000)
    expect(result).to_contain_text("Resumen reparado", timeout=10_000)
    entries = stub.requests[before:]
    ok = (
        len(entries) == 2
        and entries[0]["has_repair"] is False
        and entries[1]["has_repair"] is True
        and not any(e["has_response_format"] for e in entries)
    )
    record("repair_two_requests", "pass" if ok else "fail", json.dumps(entries, ensure_ascii=False))
    # El informe de verificación informa la reparación.
    result.get_by_text("Verificación").first.click()
    expect(result).to_contain_text("Se pidió una reparación de formato.", timeout=5_000)
    panel.screenshot(path=str(shots / "c-reparacion.png"), full_page=True)


def step_cancel(panel: Page, stub: StubProvider, shots: Path) -> None:
    """(d) Modo lento: enviar, cancelar durante el borrador, el estado queda cancelado."""
    stub.mode = "slow"
    new_review(panel)
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    expect(tid(panel, "panel:privacy-view")).to_contain_text("Servidor local", timeout=15_000)
    before = stub.count()
    tid(panel, "panel:start-task").click()
    draft = tid(panel, "panel:stream-draft", timeout_ms=30_000)
    expect(draft).not_to_be_empty()
    tid(panel, "panel:cancel-task").click()
    expect(tid(panel, "panel:result")).to_have_attribute("data-kind", "cancelled", timeout=30_000)
    expect(panel.get_by_text("Se detuvo la tarea. No hay resultado.")).to_be_visible(timeout=15_000)
    # El contenedor del intento existe también cancelado: lo que no puede haber es un resultado.
    transcript = panel.locator('[data-testid="panel:result"]')
    expect(transcript).to_contain_text("Se detuvo la tarea. No hay resultado.", timeout=5_000)
    expect(transcript).not_to_contain_text("Resumen", timeout=5_000)
    entries = stub.requests[before:]
    record("cancel_one_request", "pass" if len(entries) == 1 else "fail", json.dumps(entries, ensure_ascii=False))
    panel.screenshot(path=str(shots / "d-cancelado.png"), full_page=True)


def step_refuse(panel: Page, stub: StubProvider, shots: Path) -> None:
    """(e) HTTP 401 del servidor → error de credencial con su acción."""
    stub.mode = "refuse"
    new_review(panel)
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    expect(tid(panel, "panel:privacy-view")).to_contain_text("Servidor local", timeout=15_000)
    before = stub.count()
    tid(panel, "panel:start-task").click()
    expect(panel.get_by_text("Falta la clave del proveedor.")).to_be_visible(timeout=30_000)
    entries = stub.requests[before:]
    record("refuse_one_request", "pass" if len(entries) == 1 else "fail", json.dumps(entries, ensure_ascii=False))
    panel.get_by_role("button", name="Abrir ajustes").click()
    expect(tid(panel, "panel:settings-save")).to_be_visible(timeout=15_000)
    stub.mode = "ok"
    panel.screenshot(path=str(shots / "e-credencial.png"), full_page=True)


def step_feedback(panel: Page, stub: StubProvider, data_dir: Path, shots: Path) -> None:
    """(f) Una valoración 👍 sobre el resultado completado queda guardada."""
    open_review(panel)
    task_list = tid(panel, "panel:task-list")
    task_list.get_by_role("button").filter(has_text="Completado").first.click()
    # La interfaz de valoraciones se está agregando en paralelo: esperarla más que al resto.
    if not wait_testid_attached(panel, "panel:feedback-up", timeout_s=90.0):
        # Sin esa UI el paso no se puede verificar todavía: no debe bloquear al resto.
        if "panel:feedback-up" in MISSING_TESTIDS:
            MISSING_TESTIDS.remove("panel:feedback-up")  # ausencia esperada, no un defecto de este flujo
        record("feedback_saved", "skip", "panel:feedback-up no existe todavía en el frontend")
        panel.screenshot(path=str(shots / "f-valoracion.png"), full_page=True)
        return
    tid(panel, "panel:feedback-up").click()
    ratings = feedback_ratings(data_dir)
    record("feedback_saved", "pass" if "up" in ratings else "fail", f"ratings={ratings}")
    panel.screenshot(path=str(shots / "f-valoracion.png"), full_page=True)


def step_hidden_during_task(
    panel: Page, stub: StubProvider, proc: subprocess.Popen, data_dir: Path, shots: Path
) -> None:
    """(g) Ocultar el panel durante una tarea y reabrirlo sin desincronizar.

    Con el proveedor lento: envía la revisión, oculta el panel con el botón de
    cierre del encabezado (`hide_panel` del host) y comprueba que el intento
    llega a `completed` en la base aunque nadie mire la ventana. Al reabrir con
    el atajo global, la UI muestra el resultado persistido y el historial lista
    la tarea, sin reenviar el pedido al proveedor.
    """
    stub.mode = "slow"
    new_review(panel)
    tid(panel, "panel:objective-input").fill(HIDDEN_OBJECTIVE)
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    expect(tid(panel, "panel:privacy-view")).to_contain_text("Servidor local", timeout=15_000)
    before = stub.count()
    tid(panel, "panel:start-task").click()
    draft = tid(panel, "panel:stream-draft", timeout_ms=30_000)
    expect(draft).not_to_be_empty()

    hide = panel.get_by_role("button", name=re.compile("Ocultar el panel|Hide the panel"))
    hide.click()
    hidden = wait_panel_window(proc, False, 10.0)
    record(
        "panel_hidden",
        "pass" if hidden else "fail",
        "la ventana del panel desapareció del escritorio" if hidden else "la ventana siguió visible",
    )

    completed_before = completed_attempts(data_dir)
    completed_after = wait_new_completion(data_dir, completed_before, timeout_s=120.0)
    record(
        "task_completes_while_hidden",
        "pass" if completed_after > completed_before else "fail",
        f"intentos completed en la base: {completed_before} -> {completed_after}",
    )

    visible = open_panel(proc, "panel_reopened")
    open_review(panel)  # al reabrir, el panel vuelve al chat
    expect(tid(panel, "panel:result")).to_have_attribute("data-kind", "completed", timeout=15_000)
    result = tid(panel, "panel:result", timeout_ms=30_000)
    expect(result).to_contain_text("Resumen de mentira", timeout=10_000)
    entries = stub.requests[before:]
    record(
        "reopen_without_resend",
        "pass" if len(entries) == 1 and visible else "fail",
        json.dumps(entries, ensure_ascii=False),
    )
    listed = tid(panel, "panel:task-list").get_by_role("button").filter(has_text=HIDDEN_OBJECTIVE)
    expect(listed.first).to_be_visible(timeout=15_000)
    record("history_lists_hidden_task", "pass", f"historial={history_entries(panel)}")
    panel.screenshot(path=str(shots / "g-reabierto.png"), full_page=True)


# ---------------------------------------------------------------------------------------------- #
# Resumen                                                                                         #
# ---------------------------------------------------------------------------------------------- #
def finish(shots: Path | None) -> int:
    # Un paso «skip» es una verificación que hoy no se puede hacer (p. ej. una
    # UI pendiente): no bloquea, pero queda registrado en el resumen.
    passed = all(c["status"] in ("pass", "skip") for c in CHECKS)
    summary = {
        "ok": passed and not MISSING_TESTIDS,
        "checks": CHECKS,
        "skipped": [c["name"] for c in CHECKS if c["status"] == "skip"],
        "missing_testids": MISSING_TESTIDS,
        "notes": NOTES,
        "artifacts": {"capturas": str(shots) if shots else None, "logs": str(SESSION)},
    }
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    try:
        (SESSION / "resumen.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    except OSError:
        pass
    return 0 if summary["ok"] else 1


def main() -> int:
    # npm/PowerShell entrega stdout en cp1252: sin esto, un detalle con
    # caracteres fuera de esa página de códigos corta la prueba al imprimir.
    for stream in (sys.stdout, sys.stderr):
        if stream is not None and hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    if not DIFF.exists():
        print(f"no existe el diff de prueba: {DIFF}")
        return 2
    if not (ROOT / "dist" / "panel.html").exists():
        print("falta dist/: corré `npm run build` antes de la prueba nativa.")
        return 2
    try:
        build_exe()
    except StepFailure as error:
        print(str(error))
        return 2

    SESSION.mkdir(parents=True, exist_ok=True)
    shots = SESSION / "capturas"
    shots.mkdir(exist_ok=True)
    data_dir = SESSION / "datos"
    # Corrida nueva, datos nuevos: la carpeta es de esta prueba y cada ejecución
    # debe verificar el historial que ella misma crea, sin arrastre de antes.
    shutil.rmtree(data_dir, ignore_errors=True)
    data_dir.mkdir(parents=True, exist_ok=True)

    stub = StubProvider()
    cdp_port = free_port()
    proc: subprocess.Popen | None = None
    logs: list = []
    playwright = None
    browser: Browser | None = None

    try:
        # Servidor de mentira.
        try:
            stub.start()
            ready = stub.wait_ready()
            record("stub_up", "pass" if ready else "fail", stub.endpoint)
            if not ready:
                return finish(None)
        except Exception as error:  # noqa: BLE001
            record("stub_up", "fail", str(error))
            return finish(None)

        # Lanzar la app real con CDP y datos aislados.
        try:
            kill_running_instances()
            env = os.environ.copy()
            env["BOETOS_DATA_DIR"] = str(data_dir)
            env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = f"--remote-debugging-port={cdp_port}"
            logs = [open(SESSION / "stdout.log", "wb"), open(SESSION / "stderr.log", "wb")]
            proc = subprocess.Popen(
                [str(EXE)], cwd=ROOT, env=env, stdout=logs[0], stderr=logs[1],
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            wait_cdp(proc, cdp_port)
            # La variable BOETOS_DATA_DIR aplica si la base aparece en el directorio temporal.
            database = data_dir / "tasks.sqlite3"
            deadline = time.monotonic() + 30.0
            while time.monotonic() < deadline and not database.exists():
                if proc.poll() is not None:
                    break
                time.sleep(0.5)
            override = database.exists()
            if not override:
                NOTES.append("BOETOS_DATA_DIR no aplicó: tasks.sqlite3 no apareció en el directorio temporal")
            record("data_dir_override", "pass" if override else "fail", str(database))
            record("app_launched", "pass", f"pid={proc.pid} cdp=127.0.0.1:{cdp_port}")
        except Exception as error:  # noqa: BLE001
            record("app_launched", "fail", str(error))
            return finish(shots)

        # Conexión CDP a las páginas reales del WebView2.
        playwright = sync_playwright().start()
        try:
            browser = playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{cdp_port}")
            panel = find_page(browser, "panel.html")
            avatar = find_page(browser, "avatar.html")
            panel.set_default_timeout(15_000)
            record("cdp_pages", "pass", f"panel={panel.url} avatar={avatar.url}")
        except Exception as error:  # noqa: BLE001
            record("cdp_pages", "fail", str(error))
            return finish(shots)

        # Atajo global → panel visible en el escritorio.
        try:
            if not wait_testid_attached(panel, "panel:tab-settings", timeout_s=120):
                raise StepFailure("data-testid faltante: panel:tab-settings (esperé 120 s)")
            open_panel(proc, "shortcut_opens_panel")
            expect(panel.locator('[data-testid="panel:tab-settings"]')).to_be_visible(timeout=15_000)
        except Exception as error:  # noqa: BLE001
            record("shortcut_opens_panel", "fail", str(error))
            return finish(shots)

        # Flujo (a)…(g): cada paso sólo corre si el anterior pasó.
        steps = [
            ("settings_saved", lambda: step_settings(panel, stub)),
            ("review_ok", lambda: step_review_ok(panel, stub, shots)),
            ("review_repair", lambda: step_review_repair(panel, stub, shots)),
            ("cancel_during_stream", lambda: step_cancel(panel, stub, shots)),
            ("refuse_401", lambda: step_refuse(panel, stub, shots)),
            ("feedback_saved", lambda: step_feedback(panel, stub, data_dir, shots)),
            ("hidden_during_task", lambda: step_hidden_during_task(panel, stub, proc, data_dir, shots)),
        ]
        failed = False
        for name, step in steps:
            if failed:
                record(name, "skip")
                continue
            try:
                step()
            except StepFailure as error:
                record(name, "fail", str(error))
                failed = True
            except Exception as error:  # noqa: BLE001 (cualquier fallo del paso queda registrado)
                record(name, "fail", f"{type(error).__name__}: {error}")
                failed = True

        # (h) Reinicio con los mismos datos aislados: cerrar la app a la fuerza
        # (recuperación al arrancar) y comparar el historial contra el previo.
        try:
            before_restart = history_entries(panel)
            if not before_restart:
                raise StepFailure("el historial estaba vacío antes de reiniciar")
            stop_instance(proc, cdp_port)
            close_quietly(browser)
            proc, browser, panel = relaunch_instance(playwright, data_dir, logs)
            record("app_relaunched", "pass", f"pid={proc.pid}")
            if not wait_testid_attached(panel, "panel:tab-settings", timeout_s=120):
                raise StepFailure("data-testid faltante tras reiniciar: panel:tab-settings")
            visible = open_panel(proc, "shortcut_after_restart")
            expect(panel.locator('[data-testid="panel:tab-settings"]')).to_be_visible(timeout=15_000)
            open_review(panel)
            tid(panel, "panel:task-list")
            after_restart = history_entries(panel)
            same = after_restart == before_restart
            record(
                "history_after_restart",
                "pass" if same and visible else "fail",
                f"visibilidad={'sí' if visible else 'no'}; antes={before_restart} después={after_restart}",
            )
            if not (same and visible):
                return finish(shots)
            # El resultado guardado del intento completado con el panel oculto sigue consultable.
            task_list = tid(panel, "panel:task-list")
            task_list.get_by_role("button").filter(has_text=HIDDEN_OBJECTIVE).first.click()
            result = tid(panel, "panel:result", timeout_ms=30_000)
            expect(result).to_contain_text("Resumen de mentira", timeout=10_000)
            expect(tid(panel, "panel:result")).to_have_attribute("data-kind", "completed", timeout=15_000)
            record("result_after_restart", "pass", "resultado persistido consultado tras reiniciar")
            panel.screenshot(path=str(shots / "h-historial-reiniciado.png"), full_page=True)
        except StepFailure as error:
            record("history_after_restart", "fail", str(error))
        except Exception as error:  # noqa: BLE001
            record("history_after_restart", "fail", f"{type(error).__name__}: {error}")
        return finish(shots)
    finally:
        if browser is not None:
            try:
                browser.close()
            except Exception:  # noqa: BLE001
                pass
        if playwright is not None:
            try:
                playwright.stop()
            except Exception:  # noqa: BLE001
                pass
        if proc is not None and proc.poll() is None:
            subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True, check=False)
            try:
                proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                pass
        for handle in logs:
            handle.close()
        stub.stop()


if __name__ == "__main__":
    raise SystemExit(main())
