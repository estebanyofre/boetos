"""Mide el panel nativo con datos sintéticos, sin enviar pedidos a un proveedor."""

import argparse
import os
from contextlib import closing
from pathlib import Path
import sqlite3
import statistics
import subprocess
import tempfile
import time

from native_flow import TMP_BASE, panel_window_visible
from native_workflows import EXE, ROOT, find_page, free_port, published, wait_for
from playwright.sync_api import sync_playwright


def check_overlap(panel, data: Path) -> None:
    """Starts two approved workflows against a slow loopback stub and reads their trace."""
    from native_chat import configure
    from stub_provider import StubProvider

    stub = StubProvider()
    stub.start()
    try:
        assert stub.wait_ready()
        configure(panel, stub)
        config = panel.evaluate("window.__TAURI_INTERNALS__.invoke('chat_get_config')")
        assert config["config"]["base_url"] == f"{stub.base}/v1" and not config["credential_saved"]
        stub.mode = "slow"
        panel.evaluate("""async () => {
          const invoke = window.__TAURI_INTERNALS__.invoke;
          const manage = (request) => invoke('workflow_manage', {request});
          for (const id of ['perf_uno', 'perf_dos']) {
            await manage({action: 'save', definition: {
              schema: 'boetos.workflow/v1', id, name: id,
              permissions: {llm: {max_tokens_per_run: 1000}},
              triggers: [{id: 'manual', type: 'trigger.manual', params: {}}],
              nodes: [{id: 'model', type: 'llm.call', params: {prompt: id, max_tokens: 500}}]
            }});
            await manage({action: 'approve', id, version: 1});
          }
          await Promise.all(['perf_uno', 'perf_dos'].map(workflow_id =>
            invoke('workflow_run', {request: {workflow_id, inputs: {}}})));
        }""")
        started = time.monotonic()
        wait_for(lambda: stub.count() >= 2, 20, "el stub no recibió ambos pedidos")
        with closing(sqlite3.connect(data / "tasks.sqlite3")) as db:
            states = db.execute("""SELECT r.workflow_id, r.state, s.state FROM workflow_run r
                JOIN workflow_step s ON s.run_id = r.id
                WHERE r.workflow_id IN ('perf_uno', 'perf_dos') AND s.node_type = 'llm.call'
                ORDER BY r.workflow_id""").fetchall()
            both_running_ms = (time.monotonic() - started) * 1000
            assert states == [("perf_dos", "running", "running"), ("perf_uno", "running", "running")], states
            print(f"Two overlapping requests and two running trace steps ({both_running_ms:.1f} ms after IPC): {states}")

            def completed():
                return db.execute("""SELECT COUNT(*) FROM workflow_run
                    WHERE workflow_id IN ('perf_uno','perf_dos') AND state = 'completed'""").fetchone()[0] == 2

            wait_for(completed, 60, "las dos respuestas no quedaron completas")
        print("Both runs completed")
    finally:
        stub.stop()


def seed(path: Path) -> None:
    """Crea 5.000 tareas completas y un chat de 5.000 mensajes."""
    db = sqlite3.connect(path, timeout=10)
    with db:
        db.execute("INSERT INTO conversation(id,title,created_at) VALUES('perf','TK 203',datetime('now'))")
        stamp = db.execute("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', 'now')").fetchone()[0]
        db.executemany(
            "INSERT INTO task(id,request_id,objective,request_fingerprint,created_at) VALUES(?,?,?,?,?)",
            [(f"task-{i:04}", f"req-{i}", "Synthetic task", "fixture", stamp) for i in range(5000)],
        )
        db.executemany(
            "INSERT INTO attempt(id,task_id,attempt_no,state,created_at,ended_at) VALUES(?,?,1,'completed',?,?)",
            [(f"attempt-{i}", f"task-{i:04}", stamp, stamp) for i in range(5000)],
        )
        db.executemany(
            "INSERT INTO message(id,conversation_id,ordinal,role,content) VALUES(?,'perf',?,'user',?)",
            [(f"msg-{i}", i, "A synthetic conversation message. " * 8) for i in range(1, 5001)],
        )
    db.close()


def main() -> None:
    """Toma 30 muestras calientes de IPC y de apertura de Actividad en WebView2."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=EXE)
    parser.add_argument("--visible", action="store_true", help="show the native panel before timing")
    parser.add_argument("--workflow-overlap", action="store_true")
    args = parser.parse_args()
    exe = args.exe.resolve()
    TMP_BASE.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="boetos-perf-203-", dir=TMP_BASE) as directory:
        data = Path(directory)
        port = free_port()
        env = {**os.environ, "BOETOS_DATA_DIR": str(data),
               "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": f"--remote-debugging-port={port}"}
        app = subprocess.Popen([str(exe)], cwd=ROOT, env=env)
        try:
            wait_for(lambda: published(port, "panel.html"), 90, "no se abrió el panel")
            seed(data / "tasks.sqlite3")
            if args.visible and not panel_window_visible(app.pid):
                # A second launch invokes the single-instance callback that shows the panel.
                subprocess.run([str(exe)], cwd=ROOT, env=env, timeout=30, check=True)
                wait_for(lambda: panel_window_visible(app.pid), 15, "el panel no quedó visible")
            with sync_playwright() as playwright:
                browser = playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{port}")
                panel = find_page(browser, "panel.html")
                panel.get_by_test_id("panel:activity").wait_for(state="attached")
                result = panel.evaluate("""async () => {
                  const ipc = [], activity = [];
                  let count;
                  const button = document.querySelector('[data-testid="panel:activity"]');
                  for (let i = 0; i < 35; i++) {
                    let start = performance.now();
                    const snap = await window.__TAURI_INTERNALS__.invoke('get_activity');
                    const ms = performance.now() - start;
                    count = snap.tasks.length;
                    start = performance.now();
                    button.click();
                    while (!document.querySelector('[data-testid="activity-goal"]')) {
                      await new Promise(resolve => setTimeout(resolve, 0));
                    }
                    if (i >= 5) { ipc.push(ms); activity.push(performance.now() - start); }
                    button.click();
                    while (document.querySelector('[data-testid="activity-goal"]')) {
                      await new Promise(resolve => setTimeout(resolve, 0));
                    }
                  }
                  return {ipc, activity, count};
                }""")
                print(f"{result['count']} tasks in get_activity")
                for name in ("ipc", "activity"):
                    values = sorted(result[name])
                    print(f"{name}: median {statistics.median(values):.3f} ms, p95 {values[28]:.3f} ms")
                if args.workflow_overlap:
                    check_overlap(panel, data)
        finally:
            app.terminate()
            app.wait(timeout=20)


if __name__ == "__main__":
    main()
