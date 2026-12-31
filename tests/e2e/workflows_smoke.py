"""E2E de la ventana de workflows (TK #57): lista, lienzo, pasos, JSON, trazas, acciones e importar.

Uso, desde la raíz del repo (requiere `npm run build` previo):  python -I tests/e2e/workflows_smoke.py
Sirve `dist/` en un puerto efímero y simula el IPC del host (sin red ni ventana nativa).
"""
import json
import sys
import tempfile
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))  # `python -I` no agrega el directorio del script
from ipc_guard import mock_host, rejected  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


server = ThreadingHTTPServer(("127.0.0.1", 0), partial(Quiet, directory=str(ROOT / "dist")))
Thread(target=server.serve_forever, daemon=True).start()
origin = f"http://127.0.0.1:{server.server_port}"
shots = Path(tempfile.mkdtemp(prefix="boetos-wf-e2e-"))


def spec(type_, title, category, risk="read", ports=None, props=None):
    return {"type": type_, "version": 1, "category": category, "title": title, "description": title, "tags": [],
            "params_schema": {"type": "object", "properties": props or {}}, "outputs_schema": {}, "ports": ports or [], "expression_params": ["cond"] if type_ == "flow.if" else [],
            "examples": [], "risk": risk, "needs": [], "core": True}


CATALOG = [
    spec("trigger.poll", "Sondeo con detección de cambio", "trigger"),
    spec("trigger.manual", "A mano", "trigger"),
    spec("state.get", "Leer estado", "data"),
    spec("trigger.schedule", "Horario", "trigger", props={"cron": {"type": "string"}}),
    spec("flow.switch", "Según el caso", "flow", props={}),
    spec("flow.if", "Condición", "flow", ports=["true", "false"], props={"cond": {"type": "string"}}),
    spec("flow.sub_workflow", "Llamar a un workflow", "flow"),
    spec("llm.call", "Modelo", "ai", risk="external", props={"model": {"type": "string", "format": "llm-model"}}),
    spec("notify.toast", "Aviso", "io", risk="notify", props={"title": {"type": "string"}, "body": {"type": "string"}}),
]

CORREO = {
    "schema": "boetos.workflow/v1", "id": "correo_nuevo", "name": "Aviso de correo nuevo",
    "description": "Mide los correos sin leer y avisa si cambió.",
    "inputs": {"type": "object", "properties": {"minimo": {"type": "number", "default": 1, "description": "Mínimo para avisar"}}},
    "outputs": {}, "concurrency": {"mode": "queued", "max": 1},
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
const issuesFor = (def) => (def.id ? def.nodes.flatMap((n, i) => (n.params?.title === 'MAL' ? [{path: `/nodes/${i}/params/title`, code: 'params', message: 'título inválido'}] : [])) : [{path: '/id', code: 'workflow.id', message: 'falta el id'}]);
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
      case 'plugin:window|is_maximized': return false;
      case 'plugin:window|is_visible': return true;
      case 'get_active_theme': return theme;
      case 'get_language': return b.language ?? 'es';
      case 'client_log': return null;
      case 'cron_preview': return {valid: true, too_frequent: false, next: []};
      case 'workflow_scheduler': return {config: b.config, triggers: b.triggers};
      case 'workflow_scheduler_set': b.config = args.request.config; return {config: b.config, triggers: b.triggers};
      case 'workflow_runs': {
        const runs = b.runs[args.workflowId] ?? [];
        if (args.runId) return {kind: 'detail', run: runs.find((r) => r.id === args.runId), steps: b.steps[args.runId] ?? []};
        return {kind: 'list', runs};
      }
      case 'workflow_run': b.lastRun = args.request; return {run_id: 'r-new', state: 'running'};
      case 'workflow_cancel': return true;
      case 'workflow_answer': if (args.accept && args.value === 'mal') throw 'respuesta inválida'; b.answers = [...(b.answers ?? []), args]; return null;
      case 'workflow_webhook_status': return !!b.webhookToken;
      case 'workflow_webhook_token': b.webhookToken = `token-${++b.tokenSeq}`; return b.webhookToken;
      case 'workflow_output_cap': return !b.chatgpt;
      case 'workflow_list_models': if (b.noModels) throw 'not_configured'; return [{id: 'modelo-a', display_name: 'Modelo A'}, {id: 'modelo-b', display_name: null}];
      case 'workflow_manage': {
        const r = args.request;
        if (r.action === 'list') return {kind: 'list', workflows: clone(b.list),
          triggers: Object.fromEntries(b.list.map((w) => [w.id, b.defs[w.id]?.triggers ?? []])),
          last_runs: Object.fromEntries(Object.entries(b.runs)
            .filter(([, runs]) => runs.length)
            .map(([id, [run]]) => [id, {state: run.state, started_at: run.started_at}]))};
        if (r.action === 'catalog') return {kind: 'catalog', components: b.catalog};
        if (r.action === 'validate') return {kind: 'issues', issues: issuesFor(r.definition)};
        if (r.action === 'describe') {
          const item = b.list.find((w) => w.id === r.id);
          if (!item) throw 'not_found';
          const def = b.defs[r.id];
          return {kind: 'detail', record: {...item, hash: 'h', definition: def}, issues: [], summary: summaryOf(def), proposed: b.proposed?.[r.id] ? {definition: clone(b.proposed[r.id]), summary: {...summaryOf(b.proposed[r.id]), sends: ['datos a api.ejemplo.com']}} : null,
            versions: r.id === 'correo_nuevo' ? [{version: 2, hash: 'h2', author: 'agent', created_at: 1766000000}, {version: 1, hash: 'h', author: 'user', created_at: 1766000000}] : []};
        }
        if (r.action === 'approve') { if (b.failApprove) throw b.failApprove; if (b.needsGrant && !r.grant_mcp) throw 'needs_grants:correo:unread\\ncorreo:list'; b.lastApprove = r; b.list.find((w) => w.id === r.id).status = 'approved'; return {kind: 'list', workflows: clone(b.list)}; }
        if (r.action === 'activate') { b.list.find((w) => w.id === r.id).status = 'active'; return {kind: 'list', workflows: clone(b.list)}; }
        if (r.action === 'pause') { b.list.find((w) => w.id === r.id).status = 'paused'; return {kind: 'list', workflows: clone(b.list)}; }
        if (r.action === 'delete') { b.list = b.list.filter((w) => w.id !== r.id); return {kind: 'list', workflows: clone(b.list)}; }
        if (r.action === 'save') {
          const before = b.defs[r.definition.id];
          if (before && r.definition.permissions.net.length > before.permissions.net.length && !r.confirm_widening) throw 'widens_permissions';
          b.defs[r.definition.id] = r.definition;
          const have = b.list.find((w) => w.id === r.definition.id);
          if (have) { have.name = r.definition.name; have.status = 'draft'; }
          else b.list.push({id: r.definition.id, name: r.definition.name, status: 'draft', origin: 'user', current_version: 1, created_at: 1, updated_at: 1});
          return {kind: 'list', workflows: clone(b.list)};
        }
        if (r.action === 'search') {
          const q = (r.query ?? '').toLowerCase();
          return {kind: 'hits', components: b.catalog.filter((c) => (!r.category || c.category === r.category) && (c.title + c.type).toLowerCase().includes(q))
            .map((c) => ({type: c.type, version: 1, category: c.category, title: c.title, description: c.description, risk: c.risk, core: true}))};
        }
        if (r.action === 'templates') return {kind: 'templates', templates: []};
        if (r.action === 'version') return {kind: 'version_definition', version: r.version, definition: clone(b.defs[r.id].__old ?? b.defs[r.id])};
        throw 'unsupported ' + r.action;
      }
      default: return '__sin_simular__';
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
WATCH_NOTICE = {**RUN, "id": "aviso_carpeta", "trigger_kind": "file_watch", "state": "ignored",
                "trigger": {"kind": "file_watch", "trigger_id": "carpeta", "discarded": 20},
                "error": "carpeta · Eventos descartados porque se llenó la cola: 20",
                "started_at": 1765900000, "ended_at": 1765900000, "duration_ms": 0}

BACKEND = {
    "catalog": CATALOG,
    "config": {"paused": False, "runs_per_hour": 60, "simultaneous": 4},
    "triggers": [{"workflow_id": "correo_nuevo", "trigger_id": "sondeo", "kind": "trigger.poll", "next_fire_at": 1766090000,
                  "last_measurement_at": 1766000000, "measurements": 3, "pending_since": None, "last_error": "sin red",
                  "last_skip_at": None, "last_skip_reason": None},
                 {"workflow_id": "correo_nuevo", "trigger_id": "cron", "kind": "schedule", "next_fire_at": 1766090000,
                  "last_measurement_at": None, "measurements": 0, "pending_since": None, "last_error": None,
                  "last_skip_at": 1766000000, "last_skip_reason": "hour_limit"}],
    "list": [summary(CORREO, "active"), summary(LIMPIEZA, "draft", "agent")],
    "defs": {"correo_nuevo": CORREO, "limpieza": LIMPIEZA},
    "runs": {"correo_nuevo": [RUN, WATCH_NOTICE]},
    "steps": {"r1": [step(1, "contar", "completed", ["out"], {"unread": 3}), step(2, "hay", "completed", ["true"], True),
                      step(3, "avisar", "failed", [], None, "el aviso no se pudo mostrar")]},
}


def calls(page, command):
    return page.evaluate("(c) => invocations.filter((i) => i.command === c).map((i) => i.args)", command)


def open_window(browser, hash_=""):
    context = browser.new_context(viewport={"width": 1180, "height": 760})
    mock_host(context, MOCK.replace("__BACKEND__", json.dumps(BACKEND)), "workflows")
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
    assert not calls(page, "workflow_runs"), "la lista contiene el último run sin pedir historiales"
    expect(rows.get_by_test_id("wf:row:correo_nuevo")).to_contain_text("Próxima")
    expect(rows.get_by_test_id("wf:row:correo_nuevo")).to_contain_text("cada 10m si cambia")
    missed = rows.get_by_test_id("wf:row:correo_nuevo").get_by_test_id("schedule-miss")
    expect(missed).to_contain_text("Última omisión")
    expect(missed).to_contain_text("se alcanzó el tope horario")
    rows.get_by_test_id("wf:row:correo_nuevo").screenshot(path=shots / "workflow-schedule-miss.png")
    expect(rows.get_by_test_id("wf:row:limpieza")).to_contain_text("Del agente")
    # El tema del personaje llega a la ventana como variables CSS.
    page.wait_for_function("getComputedStyle(document.documentElement).getPropertyValue('--base').trim() === '#0b1a24'")
    # Topes globales: se guardan desde la ventana.
    page.get_by_test_id("wf:limit-hour").fill("5")
    page.get_by_test_id("wf:limit-hour").blur()
    assert calls(page, "workflow_scheduler_set")[-1]["request"]["config"]["runs_per_hour"] == 5
    expect(rows.get_by_test_id("wf:row:limpieza")).to_contain_text("Nunca corrió")

    # Abrir un workflow: lienzo con los nodos, disparador y permisos siempre visibles.
    page.get_by_test_id("wf:row:correo_nuevo").click()
    expect(page.get_by_test_id("wf:canvas")).to_be_visible()
    expect(page.get_by_test_id("wf:node:contar")).to_be_visible()
    page.wait_for_function("invocations.some(i => i.command === 'workflow_runs')")
    history_reads = len(calls(page, "workflow_runs"))
    page.evaluate("""() => {
      mockEvent('workflow_changed', null);
      mockEvent('workflows_visibility', false);
      mockEvent('workflow_changed', null);
    }""")
    page.wait_for_timeout(350)
    assert len(calls(page, "workflow_runs")) == history_reads, "la ventana oculta no pide el historial"
    page.evaluate("mockEvent('workflows_visibility', true)")
    page.wait_for_function(
        "(n) => invocations.filter(i => i.command === 'workflow_runs').length === n + 1",
        arg=history_reads,
    )
    for node in ("t:sondeo", "contar", "hay", "avisar", "sub"):
        expect(page.get_by_test_id(f"wf:node:{node.split(':')[-1]}")).to_be_visible()
    expect(page.get_by_test_id("wf:perms")).to_contain_text("avisos de escritorio")
    expect(page.get_by_test_id("wf:perms")).to_contain_text("avisa")
    expect(page.get_by_text("Mide cada 10m")).to_be_visible()
    expect(page.get_by_test_id("wf:probe:sondeo")).to_contain_text("sin red")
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
    page.get_by_test_id("wf:run:aviso_carpeta").click()
    watch_trace = page.get_by_test_id("wf:trace")
    expect(watch_trace.get_by_role("alert")).to_have_text(WATCH_NOTICE["error"])
    expect(page.get_by_test_id("wf:retry")).to_have_count(0)
    watch_trace.screenshot(path=shots / "file-watch-overflow.png")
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

    # Un run fallido se retoma desde el paso que falló.
    page.evaluate("backend.runs.correo_nuevo[0].state = 'failed'; mockEvent('workflow_changed', null)")
    page.get_by_test_id("wf:retry").click()
    retried = calls(page, "workflow_run")[-1]["request"]
    assert retried["resume_from"] == "r1" and retried["inputs"] is None, retried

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
    request = calls(page, "workflow_run")[-1]["request"]
    assert request["workflow_id"] == "correo_nuevo" and request["inputs"] == {"minimo": 5} and request["dry_run"] is True, request

    # Pausar y reanudar todos.
    page.get_by_test_id("wf:pause-all").click()
    expect(page.get_by_text("Todos los workflows están en pausa")).to_be_visible()
    assert calls(page, "workflow_scheduler_set")[-1]["request"]["config"]["paused"] is True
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

    # Editor: paleta con búsqueda, deshacer/rehacer, conexión inválida, guardado, permisos, ensayo y diff.
    page, errors = open_window(browser, "#correo_nuevo")
    page.get_by_test_id("wf:edit").click()
    expect(page.get_by_test_id("wf:editing")).to_be_visible()
    expect(page.get_by_test_id("wf:canvas")).to_have_attribute("data-editable", "true")
    page.get_by_test_id("wf:add").click()
    page.get_by_test_id("wf:palette-query").fill("Aviso")
    expect(page.get_by_test_id("wf:hit:notify.toast")).to_be_visible()
    page.get_by_test_id("wf:hit:notify.toast").click()
    expect(page.get_by_test_id("wf:node:toast")).to_be_visible()
    page.get_by_test_id("wf:undo").click()
    expect(page.get_by_test_id("wf:node:toast")).to_have_count(0)
    page.get_by_test_id("wf:redo").click()
    expect(page.get_by_test_id("wf:node:toast")).to_be_visible()

    # Conexión que cerraría un ciclo: se rechaza con motivo.
    page.get_by_test_id("wf:view:steps").click()
    page.get_by_test_id("wf:step:avisar").click()
    page.get_by_test_id("wf:connect-to").select_option("contar")
    expect(page.get_by_test_id("wf:inspector")).to_contain_text("ciclo")
    expect(page.get_by_test_id("wf:connect-go")).to_be_disabled()
    page.get_by_test_id("wf:connect-to").select_option("toast")
    expect(page.get_by_test_id("wf:connect-go")).to_be_enabled()
    page.get_by_test_id("wf:connect-go").click()
    expect(page.get_by_test_id("wf:conns")).to_contain_text("toast")

    # Parámetros desde el esquema y guardado.
    page.get_by_test_id("wf:step:toast").click()
    page.get_by_test_id("wf:input:title").fill("Hola")
    page.get_by_test_id("wf:save").click()
    saved = [c for c in calls(page, "workflow_manage") if c["request"]["action"] == "save"][-1]["request"]
    assert saved["confirm_widening"] is False
    assert any(n["id"] == "toast" and n["params"].get("title") == "Hola" for n in saved["definition"]["nodes"]), saved

    # Ampliar permisos pide confirmación explícita.
    page.get_by_test_id("wf:side:meta").click()
    page.get_by_test_id("wf:perm-net").fill("example.com")
    page.get_by_test_id("wf:perm-net").blur()
    page.get_by_test_id("wf:save").click()
    expect(page.get_by_test_id("wf:widening")).to_be_visible()
    page.get_by_test_id("wf:widening-yes").click()
    assert [c for c in calls(page, "workflow_manage") if c["request"]["action"] == "save"][-1]["request"]["confirm_widening"] is True

    # Fijar una salida y ensayar hasta un nodo: el pedido lleva `until` y `pinned`.
    page.get_by_test_id("wf:side:inspector").click()
    page.get_by_test_id("wf:pin-text").fill('{"n": 7}')
    page.get_by_test_id("wf:pin-set").click()
    expect(page.get_by_test_id("wf:pinned")).to_be_visible()
    page.get_by_test_id("wf:run-until").click()
    ran = calls(page, "workflow_run")[-1]["request"]
    assert ran["dry_run"] is True and ran["until"] == "toast" and ran["pinned"] == {"toast": {"n": 7}}, ran
    page.wait_for_timeout(300)
    page.screenshot(path=shots / "editor.png")

    # Salir y comparar versiones: el diff marca lo que cambió.
    page.get_by_test_id("wf:discard").click()
    page.evaluate("backend.defs.correo_nuevo.__old = {...backend.defs.correo_nuevo, nodes: backend.defs.correo_nuevo.nodes.slice(0, 3)}")
    page.get_by_test_id("wf:compare:1").click()
    expect(page.get_by_test_id("wf:diff")).to_be_visible()
    expect(page.get_by_test_id("wf:diff")).to_contain_text("toast")
    assert not errors, errors
    page.close()
    # Una sola selección, mover varios, JSON pendiente y abrir otro con cambios (TK #198).
    page, errors = open_window(browser, "#correo_nuevo")
    definition = "backend.defs.correo_nuevo"
    page.get_by_test_id("wf:edit").click()
    page.get_by_test_id("wf:node:avisar").click()
    page.get_by_test_id("wf:add").click()
    page.get_by_test_id("wf:palette-query").fill("Aviso")
    page.get_by_test_id("wf:hit:notify.toast").click()
    expect(page.get_by_test_id("wf:node:toast")).to_be_visible()
    page.keyboard.press("Delete")
    expect(page.get_by_test_id("wf:node:toast")).to_have_count(0)
    expect(page.get_by_test_id("wf:node:avisar")).to_be_visible()

    page.get_by_test_id("wf:node:avisar").click()
    page.get_by_test_id("wf:node:contar").click(modifiers=["Control"])
    flow = page.locator(".svelte-flow__node", has=page.get_by_test_id("wf:node:avisar"))
    other = page.locator(".svelte-flow__node", has=page.get_by_test_id("wf:node:contar"))
    before = [flow.get_attribute("style"), other.get_attribute("style")]
    page.locator(".svelte-flow__selection, .svelte-flow__node.selected").first.focus()
    page.keyboard.press("ArrowDown")
    page.wait_for_timeout(300)
    assert flow.get_attribute("style") != before[0] and other.get_attribute("style") != before[1], "no se movieron"
    page.get_by_test_id("wf:save").click()
    expect(page.get_by_test_id("wf:editing")).to_have_text("Guardado")
    saved = [c for c in calls(page, "workflow_manage") if c["request"]["action"] == "save"][-1]["request"]["definition"]
    moved = saved["ui"]["positions"]
    page.get_by_test_id("wf:undo").click()
    page.get_by_test_id("wf:save").click()
    expect(page.get_by_test_id("wf:editing")).to_have_text("Guardado")
    saved = [c for c in calls(page, "workflow_manage") if c["request"]["action"] == "save"][-1]["request"]["definition"]
    assert all(moved[n]["y"] > saved["ui"]["positions"][n]["y"] for n in ("avisar", "contar")), (moved, saved["ui"])

    page.get_by_test_id("wf:view:json").click()
    text = page.get_by_test_id("wf:json-edit")
    text.fill(text.input_value().replace('"name": "', '"name": "Editado ', 1))
    expect(page.get_by_test_id("wf:editing")).to_have_text("Sin guardar")
    page.evaluate("mockEvent('workflows_open', {id: 'limpieza'})")
    expect(page.get_by_test_id("wf:guard")).to_be_visible()
    page.get_by_test_id("wf:guard").get_by_role("button").first.click()
    page.get_by_test_id("wf:save").click()
    expect(page.get_by_test_id("wf:editing")).to_have_text("Guardado")
    saved = [c for c in calls(page, "workflow_manage") if c["request"]["action"] == "save"][-1]["request"]["definition"]
    assert saved["name"].startswith("Editado "), saved["name"]
    text.fill("{ roto")
    page.get_by_test_id("wf:view:canvas").click()
    expect(page.get_by_test_id("wf:json-error")).to_be_visible()
    page.get_by_test_id("wf:discard").click()
    expect(page.get_by_test_id("wf:guard")).to_be_visible()
    page.get_by_test_id("wf:guard-discard").click()

    # Duplicar y ensayar muestra la traza del nuevo.
    page.get_by_test_id("wf:duplicate").click()
    page.get_by_test_id("wf:rehearse").click()
    page.get_by_test_id("wf:side:runs").click()
    copy = calls(page, "workflow_run")[-1]["request"]["workflow_id"]
    assert copy.startswith("correo_nuevo_copia"), copy
    expect(page.get_by_test_id("wf:editing")).to_have_text("Guardado")
    assert any(c.get("workflowId") == copy for c in calls(page, "workflow_runs")), "no se leyó la traza del nuevo"
    assert not errors, errors
    page.close()

    # Cron del inspector, casos de `switch`, salto desde un error y aprobar desde el diff.
    page, errors = open_window(browser, "#correo_nuevo")
    page.evaluate("""backend.defs.correo_nuevo.triggers.push({id: 'hora', type: 'trigger.schedule', params: {cron: '0 9 * * *'}});
      backend.defs.correo_nuevo.nodes.push({id: 'caso', type: 'flow.switch', params: {value: '1', cases: [{name: 'urgente', equals: 1}]}, timeout: null, retry: null, on_error: 'fail', note: null});""")
    page.get_by_test_id("wf:row:correo_nuevo").click()
    page.get_by_test_id("wf:edit").click()
    page.get_by_test_id("wf:view:steps").click()
    page.get_by_test_id("wf:step:caso").click()
    expect(page.get_by_test_id("wf:inspector")).to_contain_text("urgente")
    page.get_by_test_id("wf:view:canvas").click()
    page.get_by_test_id("wf:node:hora").click()
    page.get_by_test_id("cron-expression").fill("30 7 * * *")
    page.get_by_test_id("wf:cron-apply").click()
    page.get_by_test_id("wf:view:steps").click()
    page.get_by_test_id("wf:step:avisar").click()
    page.get_by_test_id("wf:input:title").fill("MAL")
    page.get_by_test_id("wf:input:title").blur()
    page.get_by_test_id("wf:step:hay").click()
    page.get_by_test_id("wf:side:problems").click()
    page.get_by_test_id("wf:jump").click()
    expect(page.get_by_test_id("wf:input:title")).to_have_value("MAL")
    page.get_by_test_id("wf:input:title").fill("Bien")
    page.get_by_test_id("wf:save").click()
    saved = [c for c in calls(page, "workflow_manage") if c["request"]["action"] == "save"][-1]["request"]["definition"]
    assert next(x for x in saved["triggers"] if x["id"] == "hora")["params"]["cron"] == "30 7 * * *", saved["triggers"]
    expect(page.get_by_test_id("wf:editing")).to_have_text("Guardado")
    page.get_by_test_id("wf:discard").click()
    expect(page.get_by_test_id("wf:editing")).to_have_count(0)
    page.evaluate("backend.defs.correo_nuevo.__old = {...backend.defs.correo_nuevo, nodes: backend.defs.correo_nuevo.nodes.slice(0, 3)}")
    page.get_by_test_id("wf:compare:1").click()
    page.get_by_test_id("wf:cmp-approve").click()
    expect(page.get_by_test_id("wf:row:correo_nuevo")).to_contain_text("Aprobado")
    assert not errors, errors
    page.close()

    # Un cambio propuesto sobre uno en uso se ve entero antes de aprobarlo (TK #120), y no se confunde con el actual.
    page, errors = open_window(browser)
    page.evaluate("""() => {
      const now = backend.defs.correo_nuevo;
      backend.proposed = {correo_nuevo: {...now, nodes: [...now.nodes, {...now.nodes[2], id: 'segundo_aviso'}]}};
    }""")
    page.get_by_test_id("wf:row:correo_nuevo").click()
    expect(page.get_by_test_id("wf:proposal-banner")).to_contain_text("Sigue corriendo la versión actual")
    expect(page.get_by_test_id("wf:node:segundo_aviso")).to_have_count(0)
    page.get_by_test_id("wf:see-proposal").click()
    expect(page.get_by_test_id("wf:diff")).to_contain_text("segundo_aviso")
    expect(page.get_by_test_id("wf:node:segundo_aviso")).to_be_visible()
    expect(page.get_by_test_id("wf:cmp-approve")).to_have_count(0)
    # Los permisos a la vista son los de la propuesta: es lo que se va a aprobar.
    expect(page.get_by_text("datos a api.ejemplo.com")).to_be_visible()
    page.screenshot(path=shots / "wf-proposal.png")
    page.get_by_test_id("wf:view:json").click()
    expect(page.locator("#wf-view")).to_contain_text("segundo_aviso")
    page.get_by_test_id("wf:view:canvas").click()
    # Al decidirla en el chat, vuelve sola a la versión actual; la tarjeta la abre directamente.
    page.evaluate("window.kept = backend.proposed; backend.proposed = null; mockEvent('workflow_changed', null)")
    expect(page.get_by_test_id("wf:node:segundo_aviso")).to_have_count(0)
    expect(page.get_by_test_id("wf:cmp")).to_have_count(0)
    expect(page.get_by_text("datos a api.ejemplo.com")).to_have_count(0)
    page.evaluate("backend.proposed = window.kept; mockEvent('workflows_open', {id: 'correo_nuevo'})")
    expect(page.get_by_test_id("wf:node:segundo_aviso")).to_be_visible()
    assert not errors, errors
    page.close()

    # Token del webhook: se ve una sola vez, y reemplazarlo pide un segundo clic.
    page, errors = open_window(browser, "#limpieza")
    expect(page.get_by_test_id("wf:webhook-token")).to_have_count(0)
    page.evaluate("""() => {
      backend.tokenSeq = 0;
      backend.defs.correo_nuevo.triggers.push({id: 'entrada', type: 'trigger.webhook@1', params: {}, enabled: true, map: {}});
    }""")
    page.get_by_test_id("wf:row:correo_nuevo").click()
    token = page.get_by_test_id("wf:webhook-token")
    expect(token).to_contain_text("Todavía no tiene token")
    page.get_by_test_id("wf:token-new").click()
    expect(page.get_by_test_id("wf:token-value")).to_have_text("token-1")
    expect(token).to_contain_text("no se vuelve a mostrar")
    page.get_by_test_id("wf:row:limpieza").click()
    expect(token).to_have_count(0)
    page.get_by_test_id("wf:row:correo_nuevo").click()
    expect(token).to_contain_text("Ya tiene un token")
    assert "token-1" not in page.content()
    page.get_by_test_id("wf:token-new").click()
    expect(token).to_contain_text("deja de funcionar enseguida")
    page.get_by_test_id("wf:token-keep").click()
    assert len(calls(page, "workflow_webhook_token")) == 1
    page.get_by_test_id("wf:token-new").click()
    page.get_by_test_id("wf:token-new").click()
    expect(page.get_by_test_id("wf:token-value")).to_have_text("token-2")
    assert not errors, errors
    page.close()

    # Modelo de llm.call: la lista sale del proveedor configurado; vacío = el configurado.
    def add_llm(page):
        page.get_by_test_id("wf:edit").click()
        page.get_by_test_id("wf:add").click()
        page.get_by_test_id("wf:palette-query").fill("llm")
        page.get_by_test_id("wf:hit:llm.call").click()
        page.get_by_test_id("wf:view:steps").click()
        # El nodo recién insertado ya queda elegido.
        expect(page.locator('[data-testid^="wf:step:"]').last).to_have_attribute("aria-pressed", "true")

    def saved_llm(page):
        page.get_by_test_id("wf:save").click()
        saved = [c for c in calls(page, "workflow_manage") if c["request"]["action"] == "save"][-1]["request"]
        return next(n for n in saved["definition"]["nodes"] if n["type"].startswith("llm.call"))

    page, errors = open_window(browser, "#correo_nuevo")
    add_llm(page)
    select = page.get_by_test_id("wf:model-select")
    expect(select.locator("option")).to_have_text(["El configurado", "Modelo A", "modelo-b"])
    expect(select).to_have_value("")
    select.select_option("modelo-b")
    assert saved_llm(page)["params"]["model"] == "modelo-b"
    expect(page.get_by_test_id("wf:model-cap")).to_have_count(0)
    assert not errors, errors
    page.close()
    # Sin proveedor queda el campo de texto.
    page, errors = open_window(browser, "#correo_nuevo")
    page.evaluate("backend.noModels = true")
    add_llm(page)
    expect(page.get_by_test_id("wf:input:model")).to_be_visible()
    expect(page.get_by_test_id("wf:model-select")).to_have_count(0)
    assert not errors, errors
    page.close()
    # Con la cuenta de ChatGPT se avisa que no hay tope de tokens de salida.
    page, errors = open_window(browser, "#correo_nuevo")
    page.evaluate("backend.chatgpt = true")
    add_llm(page)
    expect(page.get_by_test_id("wf:model-cap")).to_contain_text("tope de tokens")
    assert not errors, errors
    page.close()
    # Pausa para la persona: la traza muestra la pregunta y manda la respuesta.
    page, errors = open_window(browser, "#correo_nuevo")
    page.evaluate("""() => {
      const run = backend.runs.correo_nuevo.find((r) => r.id === 'r1');
      const paso = backend.steps.r1[0];
      run.state = 'waiting_for_human';
      backend.steps.r1 = [...backend.steps.r1, {...paso, seq: 9, path: 'revisar', node_id: 'revisar', node_type: 'human.review_edit',
        state: 'waiting', input: {title: '¿Sale así?', message: 'Revisalo', text: 'borrador'}, output: null, error: null}];
    }""")
    page.get_by_test_id("wf:run:r1").click()
    expect(page.get_by_test_id("wf:trace")).to_contain_text("Te espera")
    card = page.get_by_test_id("wf:human:revisar")
    expect(card).to_contain_text("¿Sale así?")
    card.get_by_test_id("wf:human-text").fill("mal")
    card.get_by_test_id("wf:human-accept").click()
    expect(card.get_by_role("alert")).to_contain_text("inválida")
    card.get_by_test_id("wf:human-text").fill("corregido")
    card.get_by_test_id("wf:human-accept").click()
    expect(card.get_by_role("alert")).to_have_count(0)
    page.screenshot(path=shots / "human.png")
    sent = page.evaluate("backend.answers")
    assert sent == [{"runId": "r1", "path": "revisar", "accept": True, "value": "corregido"}], sent
    assert not errors, errors
    page.close()
    # Aprobar con herramientas MCP sin permiso: primero confirma, y solo entonces las concede.
    page, errors = open_window(browser, "#limpieza")
    page.evaluate("backend.needsGrant = true")
    page.get_by_test_id("wf:approve").click()
    dialog = page.get_by_test_id("wf:grants")
    expect(dialog).to_contain_text("correo:unread")
    expect(dialog).to_contain_text("correo:list")
    assert page.evaluate("backend.lastApprove") is None, "no se aprueba sin confirmar"
    page.screenshot(path=shots / "grants.png")
    page.get_by_test_id("wf:grants-yes").click()
    expect(page.get_by_test_id("wf:row:limpieza")).to_contain_text("Aprobado")
    expect(dialog).to_have_count(0)
    assert page.evaluate("backend.lastApprove.grant_mcp") is True
    assert not errors, errors
    page.close()
    # Diálogos con teclado (TK #96): foco adentro, Escape cierra, el foco vuelve y los atajos no actúan detrás.
    page, errors = open_window(browser, "#correo_nuevo")
    page.get_by_test_id("wf:edit").click()
    page.get_by_test_id("wf:add-note").click()
    expect(page.get_by_test_id("wf:undo")).to_be_enabled()
    opener = page.get_by_test_id("wf:shortcuts")
    opener.click()
    box = page.get_by_test_id("wf:shortcuts-dialog")
    expect(page.get_by_role("dialog", name="Atajos")).to_be_visible()
    for _ in range(4):
        page.keyboard.press("Tab")
        assert page.evaluate("!document.activeElement || document.activeElement === document.body || !!document.activeElement.closest('dialog')")
    page.keyboard.press("Control+z")
    expect(page.get_by_test_id("wf:undo")).to_be_enabled()
    page.screenshot(path=shots / "dialog.png")
    page.keyboard.press("Escape")
    expect(box).to_have_count(0)
    expect(opener).to_be_focused()
    page.keyboard.press("Control+z")
    expect(page.get_by_test_id("wf:undo")).to_be_disabled()
    # El idioma es el de Ajustes y cambia en vivo.
    page.evaluate("backend.language = 'en'; mockEvent('language_changed', null)")
    expect(page.get_by_test_id("wf:undo")).to_contain_text("Undo")
    assert not errors, errors
    page.close()
    # Un error de una acción queda a la vista tras la relectura, hasta cerrarlo.
    page, errors = open_window(browser, "#limpieza")
    page.evaluate("backend.failApprove = 'la versión cambió desde la revisión'")
    page.get_by_test_id("wf:approve").click()
    expect(page.get_by_test_id("wf:error")).to_contain_text("la versión cambió")
    page.evaluate("mockEvent('workflow_changed', null)")
    page.wait_for_timeout(400)
    expect(page.get_by_test_id("wf:error")).to_contain_text("la versión cambió")
    page.get_by_test_id("wf:error-close").click()
    expect(page.get_by_test_id("wf:error")).to_have_count(0)
    # Borrar solo con teclado: la confirmación toma el foco, Escape la cierra y el foco vuelve al botón.
    page.get_by_test_id("wf:delete").focus()
    page.keyboard.press("Enter")
    expect(page.get_by_role("alertdialog")).to_be_visible()
    assert page.evaluate("!!document.activeElement.closest('dialog')")
    page.keyboard.press("Escape")
    expect(page.get_by_test_id("wf:delete-yes")).to_have_count(0)
    expect(page.get_by_test_id("wf:delete")).to_be_focused()
    page.get_by_test_id("wf:row:correo_nuevo").click()
    expect(page.get_by_role("heading", name="Aviso de correo nuevo")).to_be_visible()
    expect(page.get_by_test_id("wf:delete-yes")).to_have_count(0)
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

assert not rejected, sorted(set(rejected))

print("ok; capturas en", shots)
