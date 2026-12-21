"""E2E de la ventana de workflows (TK #57): lista, lienzo, pasos, JSON, trazas, acciones e importar.

Uso, desde la raíz del repo (requiere `npm run build` previo):  python -I tests/e2e/workflows_smoke.py
Sirve `dist/` en un puerto efímero y simula el IPC del host (sin red ni ventana nativa).
"""
import json
import tempfile
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[2]


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


server = ThreadingHTTPServer(("127.0.0.1", 0), partial(Quiet, directory=str(ROOT / "dist")))
Thread(target=server.serve_forever, daemon=True).start()
origin = f"http://127.0.0.1:{server.server_port}"
shots = Path(tempfile.mkdtemp(prefix="boetos-wf-e2e-"))


def spec(type_, title, category, risk="read", ports=None):
    return {"type": type_, "version": 1, "category": category, "title": title, "description": title, "tags": [],
            "params_schema": {}, "outputs_schema": {}, "ports": ports or [], "expression_params": [],
            "examples": [], "risk": risk, "needs": [], "core": True}


CATALOG = [
    spec("trigger.poll", "Sondeo con detección de cambio", "trigger"),
    spec("trigger.manual", "A mano", "trigger"),
    spec("state.get", "Leer estado", "data"),
    spec("flow.if", "Condición", "flow", ports=["true", "false"]),
    spec("flow.sub_workflow", "Llamar a un workflow", "flow"),
    spec("notify.toast", "Aviso", "io", risk="notify"),
]

CORREO = {
    "schema": "boetos.workflow/v1", "id": "correo_nuevo", "name": "Aviso de correo nuevo",
    "description": "Mide los correos sin leer y avisa si cambió.",
    "inputs": {"type": "object", "properties": {"minimo": {"type": "number", "default": 1, "description": "Mínimo para avisar"}}},
    "outputs": {}, "concurrency": {"mode": "queue", "max": 1},
    "triggers": [{"id": "sondeo", "type": "trigger.poll", "params": {"every": "10m", "probe": "contar"}}],
    "nodes": [
        {"id": "contar", "type": "state.get", "params": {"key": "sin_leer", "default": 0}, "timeout": None, "retry": None, "on_error": "fail", "note": None},
        {"id": "hay", "type": "flow.if", "params": {"cond": "nodes.contar.output > 0"}, "timeout": None, "retry": None, "on_error": "fail", "note": None},
        {"id": "avisar", "type": "notify.toast", "params": {"title": "Correo nuevo", "body": "Tenés correo"}, "timeout": None, "retry": None, "on_error": "fail", "note": None},
        {"id": "sub", "type": "flow.sub_workflow", "params": {"workflow": "limpieza"}, "timeout": None, "retry": None, "on_error": "fail", "note": None},
    ],
    "edges": [
        {"from": "contar", "to": "hay", "port": None, "when": "success"},
        {"from": "hay", "to": "avisar", "port": "true", "when": "success"},
        {"from": "hay", "to": "sub", "port": "false", "when": "always"},
    ],
    "permissions": {"fs": {"read": [], "write": []}, "net": [], "mcp": [], "llm": {"max_tokens_per_run": 0}},
    "ui": {},
}
LIMPIEZA = {**CORREO, "id": "limpieza", "name": "Limpieza", "description": "", "inputs": {}, "triggers": [],
            "nodes": [CORREO["nodes"][0]], "edges": []}


def summary(definition, status, origin_="user"):
    return {"id": definition["id"], "name": definition["name"], "status": status, "origin": origin_,
            "current_version": 1, "created_at": 1766000000, "updated_at": 1766000000}


MOCK = """
window.isTauri = true;
const callbacks = [];
const listeners = {};
const clone = (v) => JSON.parse(JSON.stringify(v));
window.invocations = [];
window.mockEvent = (event, payload) => callbacks[listeners[event]]?.({event, payload});
window.backend = __BACKEND__;
const theme = {id: 'boetos-robot', builtin: true, name: {es: 'x'}, greeting: {}, pitch: 1, wave: '', silhouette: [], svg: null,
  appear: {kind: 'ring', color: '#a6fff2', particles: 10, duration_ms: 800}, vanish: {kind: 'ring', color: '#a6fff2', particles: 10, duration_ms: 850},
  palette: {base: '#0b1a24', surface: '#10252f', line: '#28414c', ink: '#edfaf8', muted: '#a4bfca', accent: '#a9f4dd', accent_ink: '#0f3440'}};
const issuesFor = (def) => (def.id ? [] : [{path: '/id', code: 'workflow.id', message: 'falta el id'}]);
const summaryOf = (def) => ({triggers: def.triggers.map((t) => 'Mide cada 10m y sigue solo si el valor cambia.'), reads: ['estado «sin_leer»'],
  writes: ['avisos de escritorio'], sends: [], risk: 'notify', cost: 'No usa el modelo.', permissions: []});
window.__TAURI_INTERNALS__ = {
  metadata: {currentWindow: {label: 'workflows'}, currentWebview: {windowLabel: 'workflows', label: 'workflows'}},
  transformCallback(callback) { return callbacks.push(callback) - 1; },
  unregisterCallback() {},
  async invoke(command, args) {
    window.invocations.push({command, args: args && clone(args)});
    const b = window.backend;
    switch (command) {
      case 'plugin:event|listen': listeners[args.event] = args.handler; return args.handler;
      case 'plugin:event|unlisten': return null;
      case 'get_active_theme': return theme;
      case 'client_log': return null;
      case 'workflow_scheduler': return {config: b.config, triggers: b.triggers};
      case 'workflow_scheduler_set': b.config = args.request.config; return {config: b.config, triggers: b.triggers};
      case 'workflow_runs': {
        const runs = b.runs[args.workflowId] ?? [];
        if (args.runId) return {kind: 'detail', run: runs.find((r) => r.id === args.runId), steps: b.steps[args.runId] ?? []};
        return {kind: 'list', runs};
      }
      case 'workflow_run': b.lastRun = args.request; return {run_id: 'r-new', state: 'running'};
      case 'workflow_cancel': return true;
      case 'workflow_manage': {
        const r = args.request;
        if (r.action === 'list') return {kind: 'list', workflows: clone(b.list)};
        if (r.action === 'catalog') return {kind: 'catalog', components: b.catalog};
        if (r.action === 'validate') return {kind: 'issues', issues: issuesFor(r.definition)};
        if (r.action === 'describe') {
          const item = b.list.find((w) => w.id === r.id);
          if (!item) throw 'not_found';
          const def = b.defs[r.id];
          return {kind: 'detail', record: {...item, hash: 'h', definition: def}, issues: [], summary: summaryOf(def), versions: []};
        }
        if (r.action === 'approve') { b.list.find((w) => w.id === r.id).status = 'approved'; return {kind: 'list', workflows: clone(b.list)}; }
        if (r.action === 'activate') { b.list.find((w) => w.id === r.id).status = 'active'; return {kind: 'list', workflows: clone(b.list)}; }
        if (r.action === 'pause') { b.list.find((w) => w.id === r.id).status = 'paused'; return {kind: 'list', workflows: clone(b.list)}; }
        if (r.action === 'delete') { b.list = b.list.filter((w) => w.id !== r.id); return {kind: 'list', workflows: clone(b.list)}; }
        if (r.action === 'save') {
          b.defs[r.definition.id] = r.definition;
          b.list.push({id: r.definition.id, name: r.definition.name, status: 'draft', origin: 'user', current_version: 1, created_at: 1, updated_at: 1});
          return {kind: 'list', workflows: clone(b.list)};
        }
        throw 'unsupported ' + r.action;
      }
      default: throw 'comando sin simular: ' + command;
    }
  },
};
"""


def step(seq, node, state, ports=None, output=None, error=None, tokens=0):
    return {"run_id": "r1", "seq": seq, "path": node, "node_id": node, "node_type": "x", "attempt": 1, "state": state,
            "input": {"key": node}, "output": output, "error": error, "ports": ports or [], "started_at": 1766000000,
            "duration_ms": 12, "tokens": tokens, "untrusted": False, "note": None, "idempotency_key": f"r1:{node}:1"}


RUN = {"id": "r1", "workflow_id": "correo_nuevo", "version": 1, "hash": "h", "trigger_kind": "poll", "state": "completed",
       "dry_run": False, "inputs": {}, "trigger": {}, "output": None, "error": None, "started_at": 1766000000,
       "ended_at": 1766000001, "duration_ms": 900, "tokens": 0, "resumed_from": None}

BACKEND = {
    "catalog": CATALOG,
    "config": {"paused": False, "runs_per_hour": 60, "simultaneous": 4},
    "triggers": [{"workflow_id": "correo_nuevo", "trigger_id": "sondeo", "kind": "trigger.poll", "next_fire_at": 1766090000,
                  "last_measurement_at": None, "measurements": 0, "pending_since": None, "last_error": None}],
    "list": [summary(CORREO, "active"), summary(LIMPIEZA, "draft", "agent")],
    "defs": {"correo_nuevo": CORREO, "limpieza": LIMPIEZA},
    "runs": {"correo_nuevo": [RUN]},
    "steps": {"r1": [step(1, "contar", "completed", ["out"], {"unread": 3}), step(2, "hay", "completed", ["true"], True),
                      step(3, "avisar", "failed", [], None, "el aviso no se pudo mostrar")]},
}


def calls(page, command):
    return page.evaluate("(c) => invocations.filter((i) => i.command === c).map((i) => i.args)", command)


def open_window(browser, hash_=""):
    context = browser.new_context(viewport={"width": 1180, "height": 760})
    context.add_init_script(MOCK.replace("__BACKEND__", json.dumps(BACKEND)))
    page = context.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto(f"{origin}/workflows.html{hash_}", wait_until="networkidle")
    return page, errors


with sync_playwright() as playwright:
    browser = playwright.chromium.launch(channel="msedge", headless=True)

    # Lista: nombre, estado, origen, último run y próxima ejecución.
    page, errors = open_window(browser)
    rows = page.get_by_test_id("wf:list")
    expect(rows.get_by_test_id("wf:row:correo_nuevo")).to_contain_text("Aviso de correo nuevo")
    expect(rows.get_by_test_id("wf:row:correo_nuevo")).to_contain_text("Activo")
    expect(rows.get_by_test_id("wf:row:correo_nuevo")).to_contain_text("Terminó")
    expect(rows.get_by_test_id("wf:row:correo_nuevo")).to_contain_text("Próxima")
    expect(rows.get_by_test_id("wf:row:limpieza")).to_contain_text("Del agente")
    expect(rows.get_by_test_id("wf:row:limpieza")).to_contain_text("Nunca corrió")

    # Abrir un workflow: lienzo con los nodos, disparador y permisos siempre visibles.
    page.get_by_test_id("wf:row:correo_nuevo").click()
    expect(page.get_by_test_id("wf:canvas")).to_be_visible()
    for node in ("t:sondeo", "contar", "hay", "avisar", "sub"):
        expect(page.get_by_test_id(f"wf:node:{node.split(':')[-1]}")).to_be_visible()
    expect(page.get_by_test_id("wf:perms")).to_contain_text("avisos de escritorio")
    expect(page.get_by_test_id("wf:perms")).to_contain_text("avisa")
    expect(page.get_by_text("Mide cada 10m")).to_be_visible()
    # Los puertos de `if` tienen nombre; la arista «siempre» lleva texto, no solo estilo.
    expect(page.locator(".svelte-flow")).to_contain_text("true")
    expect(page.locator(".svelte-flow")).to_contain_text("siempre")
    page.wait_for_timeout(300)
    page.screenshot(path=shots / "canvas.png")

    # Lienzo → pasos → JSON, con teclado entre pestañas.
    page.get_by_test_id("wf:view:steps").click()
    step_hay = page.get_by_test_id("wf:step:hay")
    expect(step_hay).to_contain_text("Condición")
    step_hay.focus()
    page.keyboard.press("Enter")
    expect(step_hay).to_have_attribute("aria-pressed", "true")
    page.get_by_test_id("wf:view:steps").focus()
    page.keyboard.press("ArrowRight")
    expect(page.get_by_test_id("wf:json")).to_contain_text('"id": "correo_nuevo"')
    page.get_by_test_id("wf:view:canvas").click()

    # Trazas: el camino recorrido, el estado de cada nodo y el detalle del paso.
    page.get_by_test_id("wf:run:r1").click()
    expect(page.get_by_test_id("wf:trace")).to_contain_text("Terminó")
    expect(page.get_by_test_id("wf:node:contar")).to_contain_text("Completo")
    expect(page.get_by_test_id("wf:node:avisar")).to_contain_text("Falló")
    expect(page.get_by_test_id("wf:node:sub")).to_contain_text("No pasó por acá")
    expect(page.locator(".wf-edge.walked")).not_to_have_count(0)
    page.get_by_test_id("wf:view:steps").click()
    page.get_by_test_id("wf:step:avisar").click()
    detail = page.get_by_test_id("wf:node-detail")
    expect(detail).to_contain_text("el aviso no se pudo mostrar")
    expect(detail).to_contain_text("Entrada")
    page.get_by_test_id("wf:view:canvas").click()
    page.wait_for_timeout(300)
    page.screenshot(path=shots / "trace.png")

    # Sub-workflow: entrar y volver.
    page.get_by_test_id("wf:enter:sub").click()
    expect(page.get_by_role("heading", name="Limpieza")).to_be_visible()
    page.get_by_test_id("wf:back").click()
    expect(page.get_by_role("heading", name="Aviso de correo nuevo")).to_be_visible()

    # Ejecutar ahora: formulario desde el JSON Schema, en seco, y el run nuevo se elige solo.
    page.get_by_test_id("wf:run").click()
    form = page.get_by_test_id("wf:run-form")
    expect(form).to_contain_text("minimo")
    form.get_by_role("spinbutton").fill("5")
    form.get_by_label("Ensayo en seco").check()
    page.get_by_test_id("wf:run-go").click()
    request = calls(page, "workflow_run")[0]["request"]
    assert request["workflow_id"] == "correo_nuevo" and request["inputs"] == {"minimo": 5} and request["dry_run"] is True, request

    # Pausar y reanudar todos.
    page.get_by_test_id("wf:pause-all").click()
    expect(page.get_by_text("Todos los workflows están en pausa")).to_be_visible()
    assert calls(page, "workflow_scheduler_set")[0]["request"]["config"]["paused"] is True
    page.get_by_test_id("wf:pause-all").click()
    expect(page.get_by_text("Todos los workflows están en pausa")).to_have_count(0)

    # Un aviso del host (workflow_changed) vuelve a leer la lista.
    page.evaluate("backend.list.push({id: 'nuevo', name: 'Recién llegado', status: 'draft', origin: 'agent', current_version: 1, created_at: 1, updated_at: 1}); backend.defs.nuevo = backend.defs.limpieza;")
    page.evaluate("mockEvent('workflow_changed', null)")
    expect(page.get_by_test_id("wf:row:nuevo")).to_contain_text("Recién llegado")

    # Aprobar un borrador y activarlo.
    page.get_by_test_id("wf:row:limpieza").click()
    page.get_by_test_id("wf:approve").click()
    assert calls(page, "workflow_manage")[-1 - 0]["request"]["action"] in ("approve", "list", "describe")
    expect(page.get_by_test_id("wf:row:limpieza")).to_contain_text("Aprobado")
    page.get_by_test_id("wf:activate").click()
    expect(page.get_by_test_id("wf:row:limpieza")).to_contain_text("Activo")

    # Borrar pide confirmación.
    page.get_by_test_id("wf:delete").click()
    expect(page.get_by_role("alertdialog")).to_be_visible()
    page.get_by_test_id("wf:delete-yes").click()
    expect(page.get_by_test_id("wf:row:limpieza")).to_have_count(0)

    # Importar: JSON roto, definición inválida y válida (queda como borrador).
    page.get_by_test_id("wf:import-open").click()
    page.get_by_test_id("wf:import-text").fill("{no es json")
    page.get_by_test_id("wf:import-check").click()
    expect(page.get_by_role("alert")).to_be_visible()
    page.get_by_test_id("wf:import-text").fill(json.dumps({**LIMPIEZA, "id": "", "name": "X"}))
    page.get_by_test_id("wf:import-check").click()
    page.get_by_test_id("wf:import-text").fill(json.dumps({**LIMPIEZA, "id": "importado", "name": "Importado"}))
    page.get_by_test_id("wf:import-save").click()
    expect(page.get_by_test_id("wf:row:importado")).to_contain_text("Borrador")
    assert any(c["request"]["action"] == "save" for c in calls(page, "workflow_manage"))
    assert not errors, errors
    page.close()

    # Abrir desde la tarjeta: el fragmento de la URL elige el workflow.
    page, errors = open_window(browser, "#correo_nuevo")
    expect(page.get_by_role("heading", name="Aviso de correo nuevo")).to_be_visible()
    # Un workflow que ya no existe vuelve a la lista sin romper la ventana.
    page.evaluate("mockEvent('workflows_open', {id: 'inexistente'})")
    expect(page.get_by_test_id("wf:error")).to_be_visible()
    assert not errors, errors
    page.close()
    browser.close()

print("ok; capturas en", shots)