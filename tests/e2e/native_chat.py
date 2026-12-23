"""Prueba nativa del chat (TK #104, solo Windows): tarjetas de aprobación y fluidez, en la app real.

Lanza `target/debug/boetos.exe` con datos aislados, un proveedor de mentira en 127.0.0.1 y la app en
inglés. Aprueba una acción que sale bien y otra que falla, y mide:

- arranque: del proceso al panel cargado (del registro de la app);
- atajo: de la tecla a que el campo del chat tiene el foco, en caliente;
- primer texto: de enviar a que se ve algo de la respuesta;
- fluidez: huecos entre cuadros y tareas largas mientras se escribe una respuesta extensa;
- chat largo: abrirlo, escribir en él y recibir una respuesta, con 200 mensajes ya guardados.

Deja los números en `%TEMP%/opencode/boetos-native-chat/mediciones.json`. Los topes son holgados
(ejecutable debug, equipo cualquiera): detectan trabas, no regresiones chicas. Requiere
`npm run build` previo. No corre si hay otro Boetos abierto, y nunca usa el proveedor de la persona:
comprueba que el destino guardado sea el local antes de enviar nada.
Uso, desde la raíz:  npm run test:native:chat   (con `-- --release` mide `target/release/boetos.exe`,
ya compilado con `cargo build --release -p boetos --locked --features custom-protocol`)
"""
from __future__ import annotations

import json
import math
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))  # `python -I` no agrega el directorio del script

from playwright.sync_api import Page, expect, sync_playwright  # noqa: E402

import native_flow as native  # noqa: E402
from stub_provider import StubProvider  # noqa: E402

SESSION = native.TMP_BASE / "boetos-native-chat"
SHORTCUT_SAMPLES = 10
# Topes en milisegundos.
LIMITS = {"arranque": 8_000, "atajo_p95": 500, "primer_texto": 1_500, "cuadro_max": 250, "cuadros_largos_pct": 5,
          "largo_abrir": 300, "largo_subir_max": 200, "largo_tecla_max": 100, "largo_cuadro_max": 250, "largo_cuadros_largos_pct": 5}
LONG_CHAT = "Long chat"

ACTIONS = (
    "Let me do both.\n"
    '```boetos-action\n{"action":"notify","title":"Native test","body":"It works"}\n```\n'
    '```boetos-action\n{"action":"forget","id":"missing-memory"}\n```\n'
)


def long_reply(first: int = 1, sections: int = 70) -> str:
    """Una respuesta extensa y variada (unos 25 kB): títulos, listas, código y tablas."""
    section = (
        "## Section {n}\n\nSome **bold** text with `code`, a [link](https://example.com) and enough words to wrap "
        "over a couple of lines in the panel, like a real explanation would.\n\n"
        "- first item with *emphasis*\n- second item\n  - nested item\n\n"
        "```rust\nfn section_{n}() -> u32 {{\n    let value = {n};\n    value * 2\n}}\n```\n\n"
        "| Name | Value |\n|---|---|\n| alpha | {n} |\n| beta | two |\n\n"
    )
    return "".join(section.format(n=n) for n in range(first, first + sections)) + "THE END"


def p95(values: list[float]) -> float:
    ordered = sorted(values)
    return ordered[math.ceil(0.95 * len(ordered)) - 1]


def send(page: Page, text: str) -> None:
    page.locator("#chat-input").fill(text)
    page.get_by_test_id("panel:chat-send").click()


def seed_long_chat(data: Path) -> None:
    """Un chat de 200 mensajes con respuestas de unos 2 kB, directo en la base (la app usa WAL)."""
    base = sqlite3.connect(data / "tasks.sqlite3", timeout=10)
    with base:
        base.execute("INSERT INTO conversation(id, title, created_at) VALUES('native-long', ?, '2026-01-01T00:00:00Z')", (LONG_CHAT,))
        base.executemany(
            "INSERT INTO message(id, conversation_id, ordinal, role, content) VALUES(?, 'native-long', ?, ?, ?)",
            [(f"native-{n}", n, "user" if n % 2 else "assistant", f"Question {n}" if n % 2 else long_reply(n, 6))
             for n in range(1, 201)],
        )
    base.close()


def configure(page: Page, stub: StubProvider) -> None:
    """Proveedor local sin clave y la app en inglés, todo desde Ajustes como lo haría la persona."""
    page.get_by_test_id("panel:tab-settings").click()
    page.get_by_test_id("settings-tab-provider").click()
    page.get_by_test_id("chat-kind").select_option("compatible")
    page.get_by_test_id("chat-url").fill(f"{stub.base}/v1")
    page.get_by_test_id("chat-model").fill("stub-model")
    page.get_by_test_id("chat-save").click()
    expect(page.get_by_test_id("chat-status")).not_to_be_empty()
    saved = page.evaluate("window.__TAURI_INTERNALS__.invoke('chat_get_config')")
    if f'"{stub.base}/v1"' not in json.dumps(saved):
        raise AssertionError("el chat no quedó apuntando al proveedor local: no se envía nada")
    page.get_by_test_id("settings-tab-system").click()
    page.get_by_test_id("language").select_option("en")
    expect(page.locator("html")).to_have_attribute("lang", "en")
    page.get_by_test_id("panel:new-conversation").click()
    expect(page.locator("#chat-input")).to_be_visible()


def check_cards(page: Page, stub: StubProvider) -> None:
    """Las dos tarjetas salen en inglés; la que falla lo dice y no pasa por permitida."""
    stub.replies = [ACTIONS, "All done."]
    send(page, "Do both things")
    cards = page.get_by_test_id("proposal:card")
    expect(cards).to_have_count(2, timeout=30_000)
    expect(cards.nth(0)).to_contain_text("Notify: Native test")
    expect(cards.nth(0)).to_contain_text("Message")
    expect(cards.nth(1)).to_contain_text("Forget a memory")
    page.screenshot(path=str(SESSION / "tarjetas-pendientes.png"))
    cards.nth(0).get_by_test_id("proposal:once").click()
    expect(cards.nth(0).get_by_test_id("proposal:state")).to_have_text("You allowed it this time — Notification shown.")
    cards.nth(1).get_by_test_id("proposal:once").click()
    expect(cards.nth(1).get_by_test_id("proposal:state")).to_have_text("Could not apply — That memory does not exist.")
    expect(cards.nth(1).get_by_test_id("proposal:state")).to_have_class(re.compile(r"\bfail\b"))
    # Con todo decidido el agente sigue solo.
    expect(page.get_by_test_id("panel:message-list").locator("li[data-role]").last).to_contain_text("All done.", timeout=30_000)
    page.screenshot(path=str(SESSION / "tarjetas-resueltas.png"))


def watch_frames(page: Page) -> None:
    """Empieza a anotar huecos entre cuadros, tareas largas y cuándo aparece el primer texto."""
    page.evaluate("""() => {
      const m = window.__m = {gaps: [], tasks: [], first: 0, sent: 0, on: true};
      let last = performance.now();
      const tick = (now) => { m.gaps.push(now - last); last = now; if (m.on) requestAnimationFrame(tick); };
      requestAnimationFrame((now) => { last = now; requestAnimationFrame(tick); });
      m.observer = new PerformanceObserver((list) => m.tasks.push(...list.getEntries().map((e) => e.duration)));
      m.observer.observe({type: 'longtask'});
      document.querySelector('[data-testid="panel:chat-send"]').addEventListener('click', () => { m.sent = performance.now(); }, {once: true});
      new MutationObserver((_, self) => {
        if (document.querySelector('[data-testid="panel:chat-draft"] .markdown')) { m.first = performance.now(); self.disconnect(); }
      }).observe(document.body, {childList: true, subtree: true});
    }""")


def seen_frames(page: Page) -> dict:
    page.wait_for_timeout(200)
    return page.evaluate("() => { const m = window.__m; m.on = false; m.observer.disconnect(); return {gaps: m.gaps, tasks: m.tasks, first: m.first - m.sent}; }")


def measure_stream(page: Page, stub: StubProvider) -> dict:
    """Una respuesta extensa, como la de un proveedor rápido: huecos entre cuadros y primer texto."""
    text = long_reply()
    stub.replies = [text]
    watch_frames(page)
    send(page, "Explain everything")
    started = time.monotonic()
    expect(page.get_by_test_id("panel:chat-draft")).to_have_count(1)
    expect(page.get_by_test_id("panel:chat-draft")).to_have_count(0, timeout=180_000)
    total = (time.monotonic() - started) * 1000
    expect(page.get_by_test_id("panel:message-list").locator("li[data-role]").last).to_contain_text("THE END")
    seen = seen_frames(page)
    gaps = seen["gaps"]
    slow = [gap for gap in gaps if gap > 50]
    return {
        "respuesta_caracteres": len(text), "duracion": round(total), "primer_texto": round(seen["first"]),
        "cuadros": len(gaps), "cuadros_largos": len(slow), "cuadros_largos_pct": round(100 * len(slow) / max(1, len(gaps)), 1),
        "cuadro_p95": round(p95(gaps)), "cuadro_max": round(max(gaps)),
        "tareas_largas": len(seen["tasks"]), "tareas_largas_ms": round(sum(seen["tasks"])),
    }


def measure_long_chat(page: Page, stub: StubProvider) -> dict:
    """Abrir un chat de 200 mensajes, escribir en él y recibir una respuesta."""
    page.reload()  # la lista de chats se lee al cargar
    expect(page.get_by_test_id("panel:history-toggle")).to_be_visible(timeout=30_000)
    page.get_by_test_id("panel:history-toggle").click()
    entry = page.locator(".conv-open").filter(has_text=LONG_CHAT)
    expect(entry).to_be_visible()
    # Del clic al primer cuadro con lo último de ese chat dibujado.
    opened = page.evaluate("""() => new Promise((done) => {
      const button = [...document.querySelectorAll('.conv-open')].find((b) => b.textContent.includes('Long chat'));
      const start = performance.now();
      const check = () => document.querySelector('[data-testid="panel:message-list"] > li:last-child')?.textContent.includes('Section 205')
        ? requestAnimationFrame(() => done(performance.now() - start)) : requestAnimationFrame(check);
      button.click();
      check();
    })""")
    page.wait_for_timeout(500)
    watch_frames(page)
    page.locator("#chat-input").press_sequentially("typing in a long chat should feel light", delay=25)
    typing = seen_frames(page)["gaps"]
    # Subir trae los mensajes anteriores hasta el primero. Se sube desde la página: buscar un texto
    # con Playwright recorre todo el chat en el mismo hilo y ensuciaría la medición.
    watch_frames(page)
    page.evaluate("""() => new Promise((done) => {
      const box = document.querySelector('.messages-scroll');
      const limit = performance.now() + 10000;
      const top = () => {
        if (!document.querySelector('[data-testid="panel:earlier"]') || performance.now() > limit) return done();
        box.scrollTop = 0;
        setTimeout(top, 100);
      };
      top();
    })""")
    climb = seen_frames(page)["gaps"]
    expect(page.get_by_text("Question 1", exact=True)).to_have_count(1)
    page.evaluate("document.querySelector('.messages-scroll').scrollTop = 1e9")
    stream = measure_stream(page, stub)
    return {"largo_subir_max": round(max(climb)), "largo_abrir": round(opened), "largo_tecla_max": round(max(typing)),
            **{f"largo_{name}": stream[name] for name in ("primer_texto", "cuadros_largos", "cuadros_largos_pct", "cuadro_p95", "cuadro_max")}}


def measure_shortcut(page: Page, proc: subprocess.Popen) -> list[float]:
    """De la tecla a que el campo del chat puede recibir texto, con el panel ya creado."""
    page.evaluate("""() => {
      window.__ready = 0;
      const mark = () => requestAnimationFrame(() => {
        if (document.hasFocus() && document.activeElement?.id === 'chat-input') window.__ready ||= Date.now();
      });
      window.addEventListener('focus', mark);
      document.addEventListener('focusin', mark);
    }""")
    samples = []
    for _ in range(SHORTCUT_SAMPLES):
        page.get_by_test_id("panel:close").click()
        if not native.wait_panel_window(proc, False, 10):
            raise AssertionError("el panel no se ocultó")
        page.wait_for_timeout(400)
        page.evaluate("window.__ready = 0")
        pressed = time.time() * 1000
        native.press_panel_shortcut()
        # La CSP de la app no admite `wait_for_function`: se consulta, y la hora la anota la página.
        ready, deadline = 0, time.monotonic() + 10
        while not ready and time.monotonic() < deadline:
            page.wait_for_timeout(30)
            ready = page.evaluate("window.__ready")
        if not ready:
            raise AssertionError("el campo del chat no recibió el foco tras el atajo")
        samples.append(ready - pressed)
    return samples


def startup_ms(data: Path) -> int:
    log = (data / "logs" / "boetos.log").read_text("utf-8", errors="replace")
    found = re.search(r"\[\+(\d+)ms\] panel: página Finished", log)
    if not found:
        raise AssertionError("el registro no dice cuándo cargó el panel")
    return int(found.group(1))


def main() -> int:
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    if native.boetos_running():
        print("Hay un Boetos abierto: cerralo antes de correr esta prueba (no lo cierro yo).")
        return 2
    if "--release" in sys.argv:
        native.EXE = native.ROOT / "target" / "release" / "boetos.exe"
    else:
        native.build_exe()
    shutil.rmtree(SESSION, ignore_errors=True)
    data = SESSION / "datos"
    data.mkdir(parents=True)
    native.SESSION = SESSION  # ahí busca `wait_cdp` el registro si la app no arranca
    stub = StubProvider()
    stub.start()
    stub.mode = "chat"
    port = native.free_port()
    env = {**os.environ, "BOETOS_DATA_DIR": str(data),
           "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": f"--remote-debugging-port={port}"}
    with open(SESSION / "stderr.log", "wb") as errors:
        proc = subprocess.Popen([str(native.EXE)], cwd=native.ROOT, env=env, stdout=errors, stderr=errors,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            native.wait_cdp(proc, port)
            with sync_playwright() as playwright:
                browser = playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{port}")
                page = native.find_page(browser, "panel.html")
                page.set_default_timeout(15_000)
                expect(page.get_by_test_id("panel:tab-settings")).to_be_attached(timeout=60_000)
                if not native.open_panel(proc, "panel_abierto"):
                    raise AssertionError("el panel no se abrió")
                configure(page, stub)
                check_cards(page, stub)
                print("ok: tarjetas en inglés, una aprobada y una fallida", flush=True)
                page.get_by_test_id("panel:new-conversation").click()
                measures = {"arranque": startup_ms(data), **measure_stream(page, stub)}
                page.screenshot(path=str(SESSION / "respuesta-larga.png"))
                seed_long_chat(data)
                measures |= measure_long_chat(page, stub)
                page.screenshot(path=str(SESSION / "chat-largo.png"))
                if native.session_locked():
                    print("OMITIDO: sesión bloqueada, el atajo no se midió")
                else:
                    samples = measure_shortcut(page, proc)
                    measures["atajo_mediana"] = round(sorted(samples)[len(samples) // 2])
                    measures["atajo_p95"] = round(p95(samples))
                browser.close()
        finally:
            subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True, check=False)
            stub.stop()
    (SESSION / "mediciones.json").write_text(json.dumps(measures, indent=2), encoding="utf-8")
    print(json.dumps(measures, indent=2))
    over = [f"{name}={measures[name]} (tope {limit})" for name, limit in LIMITS.items() if measures.get(name, 0) > limit]
    if over:
        print("FALLA: " + "; ".join(over))
        return 1
    print(f"ok; capturas y mediciones en {SESSION}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
