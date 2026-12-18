"""Prueba nativa de punta a punta en Windows, sin red real ni claves.

Lanza la app real (`target/debug/boetos.exe`), abre el panel con el atajo
global (Ctrl+Mayús+Espacio inyectado con `keybd_event`) y maneja la interfaz
real con Playwright conectado por CDP al WebView2. El proveedor es un servidor
de mentira en `127.0.0.1` (`stub_provider.py`): ni internet ni claves.

Uso, desde la raíz del repo:  npm run test:native   (o `python -I tests/e2e/native_flow.py`)

Antes: `npm run build` (la app sirve `dist/`). Si falta el ejecutable, se
compila con `cargo build -p boetos --features custom-protocol --locked`.

La prueba abre ventanas de verdad en el escritorio. El shell es de instancia
única: si hay otra instancia de Boetos abierta, esta prueba la cierra.

Variables de la app: `BOETOS_DATA_DIR=<temporal>` (la app no toca los datos
reales) y `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<n>`.
Al terminar imprime un resumen JSON con cada comprobación y sale con 0 sólo si
todo pasó. Los `data-testid` que falten se listan en el resumen.
"""
from __future__ import annotations

import json
import os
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

from playwright.sync_api import Browser, Page, expect, sync_playwright  # noqa: E402

from stub_provider import StubProvider  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
EXE = ROOT / "target" / "debug" / "boetos.exe"
DIFF = ROOT / "crates" / "boetos-review" / "evals" / "cases" / "30-spanish-comments" / "diff.patch"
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


def build_exe_if_missing() -> None:
    if EXE.exists():
        return
    print("compilando el ejecutable (cargo build -p boetos --features custom-protocol --locked)…", flush=True)
    result = subprocess.run(
        ["cargo", "build", "-p", "boetos", "--features", "custom-protocol", "--locked"],
        cwd=ROOT, capture_output=True, text=True, timeout=600,
    )
    if result.returncode != 0 or not EXE.exists():
        raise StepFailure(f"no se pudo compilar boetos.exe: {result.stderr[-2000:]}")


def wait_cdp(proc: subprocess.Popen, port: int) -> None:
    deadline = time.monotonic() + LAUNCH_TIMEOUT
    url = f"http://127.0.0.1:{port}/json/version"
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            stderr = (SESSION / "stderr.log").read_text("utf-8", errors="replace")
            raise StepFailure(f"la app terminó durante el arranque (código {proc.returncode}): {stderr[-1500:]}")
        try:
            with urllib.request.urlopen(url, timeout=1.0) as response:  # noqa: S310
                if response.status == 200:
                    return
        except OSError:
            time.sleep(0.4)
    raise StepFailure(f"el puerto de depuración {port} no respondió en {LAUNCH_TIMEOUT:.0f} s")


def find_page(browser: Browser, suffix: str, timeout_s: float = 30.0) -> Page:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        for context in browser.contexts:
            for page in context.pages:
                if page.url.endswith(suffix):
                    return page
        time.sleep(0.5)
    raise StepFailure(f"no se encontró la página {suffix} por CDP")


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


# ---------------------------------------------------------------------------------------------- #
# Pasos (a)…(f)                                                                                   #
# ---------------------------------------------------------------------------------------------- #
def step_settings(panel: Page, stub: StubProvider) -> None:
    """(a) Ajustes: proveedor stub + endpoint local + JsonText; guardar."""
    tid(panel, "panel:tab-settings").click()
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
    panel.get_by_role("button", name="Nueva tarea").first.click()
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    privacy = tid(panel, "panel:privacy-view")
    expect(privacy).to_contain_text("Servidor local", timeout=15_000)
    expect(privacy).to_contain_text(stub.endpoint, timeout=5_000)
    expect(privacy).to_contain_text("Este destino no usa una clave guardada.", timeout=5_000)
    return stub.count()


def step_review_ok(panel: Page, stub: StubProvider, shots: Path) -> None:
    """(b) Revisión completa: destino local, un pedido, resultado con referencias."""
    tid(panel, "panel:tab-conversation").click()
    before = open_new_review(panel, stub)
    tid(panel, "panel:send-review").click()
    result = tid(panel, "panel:result", timeout_ms=60_000)
    expect(result).to_contain_text("Resumen de mentira", timeout=10_000)
    expect(tid(panel, "panel:activity-state")).to_contain_text("Completado", timeout=15_000)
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
    panel.get_by_role("button", name="Nueva tarea").first.click()
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    expect(tid(panel, "panel:privacy-view")).to_contain_text("Servidor local", timeout=15_000)
    before = stub.count()
    tid(panel, "panel:send-review").click()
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
    panel.get_by_role("button", name="Nueva tarea").first.click()
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    expect(tid(panel, "panel:privacy-view")).to_contain_text("Servidor local", timeout=15_000)
    before = stub.count()
    tid(panel, "panel:send-review").click()
    draft = tid(panel, "panel:stream-draft", timeout_ms=30_000)
    expect(draft).not_to_be_empty()
    tid(panel, "panel:cancel-task").click()
    expect(tid(panel, "panel:activity-state")).to_contain_text("Cancelado", timeout=30_000)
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
    panel.get_by_role("button", name="Nueva tarea").first.click()
    tid(panel, "panel:diff-input").fill(DIFF.read_text("utf-8"))
    tid(panel, "panel:prepare-review").click()
    expect(tid(panel, "panel:privacy-view")).to_contain_text("Servidor local", timeout=15_000)
    before = stub.count()
    tid(panel, "panel:send-review").click()
    expect(panel.get_by_text("Falta la clave del proveedor.")).to_be_visible(timeout=30_000)
    entries = stub.requests[before:]
    record("refuse_one_request", "pass" if len(entries) == 1 else "fail", json.dumps(entries, ensure_ascii=False))
    panel.get_by_role("button", name="Abrir ajustes").click()
    expect(tid(panel, "panel:settings-save")).to_be_visible(timeout=15_000)
    stub.mode = "ok"
    panel.screenshot(path=str(shots / "e-credencial.png"), full_page=True)


def step_feedback(panel: Page, stub: StubProvider, data_dir: Path, shots: Path) -> None:
    """(f) Una valoración 👍 sobre el resultado completado queda guardada."""
    tid(panel, "panel:tab-conversation").click()
    task_list = tid(panel, "panel:task-list")
    task_list.get_by_role("button").filter(has_text="Completado").first.click()
    # La interfaz de valoraciones se está agregando en paralelo: esperarla más que al resto.
    feedback = tid(panel, "panel:feedback-up", timeout_ms=120_000)
    feedback.click()
    ratings = feedback_ratings(data_dir)
    record("feedback_saved", "pass" if "up" in ratings else "fail", f"ratings={ratings}")
    panel.screenshot(path=str(shots / "f-valoracion.png"), full_page=True)


# ---------------------------------------------------------------------------------------------- #
# Resumen                                                                                         #
# ---------------------------------------------------------------------------------------------- #
def finish(shots: Path | None) -> int:
    passed = all(c["status"] == "pass" for c in CHECKS)
    summary = {
        "ok": passed and not MISSING_TESTIDS,
        "checks": CHECKS,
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
    if not DIFF.exists():
        print(f"no existe el diff de prueba: {DIFF}")
        return 2
    if not (ROOT / "dist" / "panel.html").exists():
        print("falta dist/: corré `npm run build` antes de la prueba nativa.")
        return 2
    try:
        build_exe_if_missing()
    except StepFailure as error:
        print(str(error))
        return 2

    SESSION.mkdir(parents=True, exist_ok=True)
    shots = SESSION / "capturas"
    shots.mkdir(exist_ok=True)
    data_dir = SESSION / "datos"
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
            if not wait_testid_attached(panel, "panel:tab-conversation", timeout_s=120):
                raise StepFailure("data-testid faltante: panel:tab-conversation (esperé 120 s)")
            press_panel_shortcut()
            visible = False
            for attempt in range(2):
                for _ in range(50):
                    if panel_window_visible(proc.pid):
                        visible = True
                        break
                    time.sleep(0.2)
                if visible:
                    break
                press_panel_shortcut()  # reintento único
            expect(panel.locator('[data-testid="panel:tab-conversation"]')).to_be_visible(timeout=15_000)
            record(
                "shortcut_opens_panel",
                "pass" if visible else "fail",
                "ventana del panel visible en el escritorio" if visible else "la ventana no se hizo visible",
            )
        except Exception as error:  # noqa: BLE001
            record("shortcut_opens_panel", "fail", str(error))
            return finish(shots)

        # Flujo (a)…(f): cada paso sólo corre si el anterior pasó.
        steps = [
            ("settings_saved", lambda: step_settings(panel, stub)),
            ("review_ok", lambda: step_review_ok(panel, stub, shots)),
            ("review_repair", lambda: step_review_repair(panel, stub, shots)),
            ("cancel_during_stream", lambda: step_cancel(panel, stub, shots)),
            ("refuse_401", lambda: step_refuse(panel, stub, shots)),
            ("feedback_saved", lambda: step_feedback(panel, stub, data_dir, shots)),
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
