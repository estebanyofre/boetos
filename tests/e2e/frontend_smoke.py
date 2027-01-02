"""Pruebas de navegador del frontend (Playwright, Edge). Requiere `npm run build` previo.

Uso, desde la raíz del repo:  python -I tests/e2e/frontend_smoke.py
Sirve `dist/` en un puerto efímero; no usa red ni el host nativo (IPC simulado).
"""
import base64
import json
import os
import re
import sys
import tempfile
from datetime import datetime, timedelta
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
shots = Path(tempfile.mkdtemp(prefix="boetos-e2e-"))

# Ventana de avatar nativa simulada: captura la máscara que el frontend envía al host.
AVATAR_MOCK = """
window.isTauri = true;
const callbacks = [];
const listeners = {};
window.hitMasks = [];
window.mockEvent = (event, payload) => callbacks[listeners[event]]?.({ event, payload });
window.__TAURI_INTERNALS__ = {
  transformCallback(callback) { return callbacks.push(callback) - 1; },
  unregisterCallback() {},
  async invoke(command, args) {
    switch (command) {
      case 'plugin:event|listen':
        listeners[args.event] = args.handler;
        return args.handler;
      case 'cron_preview': {
        // Mínima validación de prueba: 5 o 6 campos; «*/N * * * * *» dispara demasiado seguido.
        const fields = args.expression.trim().split(/\\s+/);
        if (![5, 6].includes(fields.length) || fields.some((f) => !/^[\\d*,\\/\\-a-z]+$/i.test(f))) return {valid: false, too_frequent: false, next: []};
        if (fields.length === 6 && fields[0].includes('*')) return {valid: true, too_frequent: true, next: []};
        return {valid: true, too_frequent: false, next: [1766090000, 1766176400, 1766262800]};
      }
      case 'plugin:window|set_size':
      case 'plugin:window|start_resize_dragging':
        return null;
      case 'get_active_theme':
        return window.mockTheme ?? null;
      case 'get_language':
        return window.mockLanguage ?? 'es';
      case 'get_shell_snapshot':
        return {schema_version: 1, visible: true, activity: {state: 'idle', stage: null}};
      case 'workflow_waiting':
        return true;
      case 'set_avatar_hit_mask':
        window.hitMasks.push(args.regions);
        return null;
      case 'begin_gesture':
      case 'show_avatar_menu':
      case 'set_demo_activity':
        if (command === 'set_demo_activity') window.mockEvent('demo_activity', args.activity);
        return null;
      default:
        return '__sin_simular__';
    }
  },
};
"""

# Temas de prueba: el integrado (sin SVG) y uno de la persona con SVG, silueta y efecto propios.
THEME_ROBOT = {
    "id": "boetos-robot", "builtin": True,
    "name": {"es": "Boetos (robot teal)", "en": "Boetos (teal robot)"}, "greeting": {},
    "palette": {"base": "#0b1a24", "surface": "#10252f", "line": "#28414c", "ink": "#edfaf8",
                "muted": "#a4bfca", "accent": "#a9f4dd", "accent_ink": "#0f3440", "bar": "#0e222c",
                "hover": "#173540", "active": "#173a43", "raised": "#1b3641", "raised_hover": "#244753",
                "outline": "#3b5c67", "field": "#132f3a"},
    "appear": {"kind": "ring", "color": "#a6fff2", "particles": 10, "duration_ms": 800},
    "vanish": {"kind": "ring", "color": "#a6fff2", "particles": 10, "duration_ms": 850},
    "pitch": 1.0, "wave": "", "silhouette": [], "svg": None,
}
THEME_ORANGE = {
    "id": "naranja", "builtin": False,
    "name": {"es": "Naranja de prueba", "en": "Test orange"}, "greeting": {},
    "palette": {"base": "#24120a", "surface": "#341c10", "line": "#5a3320", "ink": "#fff1e6",
                "muted": "#d9b9a3", "accent": "#ff9a1f", "accent_ink": "#2a1200",
                "bar": None, "hover": None, "active": None, "raised": None, "raised_hover": None, "outline": None, "field": None},
    "appear": {"kind": "burst", "color": "#ffb347", "particles": 12, "duration_ms": 700},
    "vanish": {"kind": "fade", "color": "#ffb347", "particles": 0, "duration_ms": 500},
    "pitch": 1.25, "wave": "triangle",
    "silhouette": [{"x": 40, "y": 30, "width": 120, "height": 140}, {"x": 60, "y": 150, "width": 80, "height": 30}],
    "svg": '<svg viewBox="0 0 200 200"><g class="body-rig" style="transform-origin:100px 170px">'
           '<circle id="orange-body" cx="100" cy="100" r="60" fill="#ff9a1f"/>'
           '<g class="eyes"><circle cx="80" cy="90" r="6" fill="#2a1200"/><circle cx="120" cy="90" r="6" fill="#2a1200"/></g>'
           '</g></svg>',
}
# IPC nativo simulado. El estado vive en `window.backend` para que cada prueba lo controle.
def builtin_theme_views():
    """Los personajes integrados con dibujo propio, tal como los entrega el host al frontend."""
    optional = ["bar", "hover", "active", "raised", "raised_hover", "outline", "field"]
    views = []
    for theme_dir in sorted((ROOT / "src-tauri" / "themes").iterdir()):
        if not (theme_dir / "character.svg").exists():
            continue
        manifest = json.loads((theme_dir / "theme.json").read_text(encoding="utf-8"))
        views.append({
            "id": theme_dir.name, "builtin": True, "name": manifest["name"], "greeting": manifest["greeting"],
            "palette": {**{k: None for k in optional}, **manifest["palette"]},
            "appear": manifest["vfx"]["appear"], "vanish": manifest["vfx"]["vanish"],
            "pitch": manifest["sound"]["pitch"], "wave": manifest["sound"]["wave"],
            "silhouette": manifest["silhouette"], "svg": (theme_dir / "character.svg").read_text(encoding="utf-8"),
        })
    return views

NATIVE_MOCK = """
window.isTauri = true;
const callbacks = [];
const listeners = {};
let chunkIndex = 0;
let streamId = null;
const clone = (v) => JSON.parse(JSON.stringify(v));
/** Configuración del chat como la arma el host: la clave vale solo para su familia y su destino. */
const chatView = () => {
  const {config} = window.backend.chat;
  const target = config?.base_url ? new URL(config.base_url).origin : null;
  return clone({config, saved_keys: window.backend.savedKeys,
    credential_saved: window.backend.savedKeys.some((key) => key.kind === config?.kind && key.destination === target)});
};
window.invocations = [];
window.backend = {
  snapshot: {schema_version: 1, cursor: 0, tasks: []},
  tasks: {},
  hold: false,
  release: null,
  started: {task_id: 't-new', attempt_id: 'a-new'},
  plans: [],
  skills: [],
  themes: {default: 'boetos-robot', warnings: [], list: __THEMES__},
  chatgpt: {connected: false, plan_enabled: false, registered: false, email: null, show_welcome: false, revocation_unconfirmed: false},
  savedKeys: [], usageOpened: 0, holdLogin: false,
  chat: {config: null, saved: false, hold: false, release: null, models: [{id: 'gemini-2.5-flash', display_name: 'Gemini 2.5 Flash'}, {id: 'gemini-2.5-pro', display_name: null}]},
  conversations: [],
  messages: {},
  convSeq: 0,
  msgSeq: 0,
  busyDelete: false,
  // Perfiles y catálogo MCP: estado por perfil con las mismas reglas que profile_ipc.rs.
  profiles: {
    options: [{provider_id: 'demo', model: 'certified-1', reasoning: ['medium']}],
    items: [{id: 'fs-mcp', name: 'fs-mcp', kind: 'mcp_server', version: '1.0.0', read_only: true}],
    saved: [],
    assignments: [],
  },
  settings: {
    settings: {provider_id: 'demo', endpoint: 'https://api.example.test/v1', model: 'm1', context_window: 32000,
      output_mode: 'json_schema', max_completion_tokens: 2000, language: 'es'},
    credential_reference: 'demo', credential_saved: true, model_evaluated: false,
    evaluated_models: [{provider_id: 'demo', model: 'certified-1', context_window: 128000,
      output_mode: 'json_schema', prompt_version: 'diff_summary@1.1.0', max_completion_tokens: 4000,
      evaluated_at: 1700000000, metrics: {cases: 30, schema_conformance: 1.0,
        invented_confirmed_references: 0, repair_rate: 0.05, expected_file_coverage: 1.0,
        required_topics_literal: 1.0, forbidden_claims_found: 0, language_match: 1.0,
        judge_mean: 4.5, judge_min: 4}}],
  },
};
// Reglas del host para perfiles (profile_ipc.rs): forma de ids, textos recortados con tope,
// par provider+model evaluado con nivel declarado, temporal con prompt y vencimiento
// estrictamente futuro, permanente sin campos propios y predefinidos derivados del primer
// modelo del catálogo. Un comando rechazado rechaza la promesa con el mismo snake_case.
const PID = /^[a-z0-9_-]{1,100}$/;
const LEVEL_RANK = {low: 0, medium: 1, high: 2};
const LEVEL_NAME = ['low', 'medium', 'high'];
window.validItemId = (id) => typeof id === 'string' && id.length > 0 && id.length <= 200 && !/\\s/.test(id);
window.profilesNow = () => Math.floor(Date.now() / 1000);
window.predefinedProfiles = () => {
  const first = window.backend.profiles.options[0];
  if (!first) return [];
  const levels = first.reasoning.map((r) => LEVEL_RANK[r]).sort((a, b) => a - b);
  const base = {kind: 'predefined', provider_id: first.provider_id, model: first.model};
  return [
    {...base, id: 'predefined-rapido', name: 'Rápido', reasoning: LEVEL_NAME[levels[0]]},
    {...base, id: 'predefined-profundo', name: 'Profundo', reasoning: LEVEL_NAME[levels[levels.length - 1]]},
  ];
};
window.ensureAssignable = (profileId) => {
  if (!PID.test(profileId)) throw 'invalid_input';
  const state = window.backend.profiles;
  if (profileId === 'predefined-rapido' || profileId === 'predefined-profundo') {
    if (!state.options.length) throw 'not_found';
    return;
  }
  const saved = state.saved.find((p) => p.id === profileId);
  if (!saved) throw 'not_found';
  const option = state.options.find((o) => o.provider_id === saved.provider_id && o.model === saved.model);
  if (!option || !option.reasoning.includes(saved.reasoning)) throw 'invalid_input';
  if (saved.kind === 'temporary' && saved.expires_at <= window.profilesNow()) throw 'invalid_input';
};
window.cleanProfileInput = (input) => {
  const invalid = () => ({error: 'invalid_input'});
  if (!input || !PID.test(input.id) || input.id.startsWith('predefined-')) return invalid();
  if (input.kind !== 'permanent' && input.kind !== 'temporary') return invalid();
  if (!['low', 'medium', 'high'].includes(input.reasoning)) return invalid();
  const text = (value) => {
    const trimmed = String(value ?? '').trim();
    return trimmed && [...trimmed].length <= 200 ? trimmed : null;
  };
  const name = text(input.name);
  const provider = text(input.provider_id);
  const model = text(input.model);
  if (!name || !provider || !model) return invalid();
  let prompt = null;
  let expiresAt = null;
  if (input.kind === 'temporary') {
    prompt = text(input.prompt);
    if (!prompt) return invalid();
    expiresAt = input.expires_at;
    if (typeof expiresAt !== 'number' || expiresAt <= window.profilesNow()) return invalid();
  } else if (input.prompt != null || input.expires_at != null) {
    return invalid();
  }
  const option = window.backend.profiles.options.find(
    (o) => o.provider_id === provider && o.model === model && o.reasoning.includes(input.reasoning));
  if (!option) return invalid();
  const profile = {id: input.id, name, kind: input.kind, provider_id: provider, model, reasoning: input.reasoning};
  if (prompt !== null) profile.prompt = prompt;
  if (expiresAt !== null) profile.expires_at = expiresAt;
  return {profile};
};
window.mockEvent = (event, payload) => callbacks[listeners[event]]({event, payload});
window.sendChunk = (attempt_id, text, task_id = 't1') =>
  callbacks[streamId]({index: chunkIndex++, message: {task_id, attempt_id, text}});
window.ev = (seq, task_id, attempt_id, state, stage = null, type = 'state_changed') => ({
  seq, schema_version: 1, task_id, attempt_id, event_type: type, state, stage,
  message_key: 'task.' + (stage ?? state), message_args: {}, created_at: '2026-12-17T10:00:00Z',
});
window.attempt = (id, number, state, stage = null, extra = {}) => ({
  id, number, state, stage, error_code: null, result: null,
  metadata: {provider_id: null, model: null, prompt_version: null, params: null, input_tokens: null,
    output_tokens: null, first_token_ms: null, duration_ms: null},
  created_at: '2026-12-17T10:00:0' + number + 'Z', ended_at: null, ...extra,
});
window.result = (summary) => ({
  output_schema_version: 1, summary, result: {}, references: [], validation: {}, omissions: [],
});
window.task = (id, objective, attempts) => ({id, objective, created_at: '2026-12-17T10:00:00Z', attempts});
window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
window.__TAURI_INTERNALS__ = {
  metadata: {currentWindow: {label: 'panel'}, currentWebview: {windowLabel: 'panel', label: 'panel'}},
  transformCallback(callback) { return callbacks.push(callback) - 1; },
  unregisterCallback() {},
  async invoke(command, args) {
    window.invocations.push({command, args: args && JSON.parse(JSON.stringify(args, (k, v) => v && v.id !== undefined && v.onmessage !== undefined ? {channel: v.id} : v))});
    switch (command) {
      case 'plugin:event|listen':
        listeners[args.event] = args.handler;
        return args.handler;
      case 'cron_preview': {
        // Mínima validación de prueba: 5 o 6 campos; «*/N * * * * *» dispara demasiado seguido.
        const fields = args.expression.trim().split(/\\s+/);
        if (![5, 6].includes(fields.length) || fields.some((f) => !/^[\\d*,\\/\\-a-z]+$/i.test(f))) return {valid: false, too_frequent: false, next: []};
        if (fields.length === 6 && fields[0].includes('*')) return {valid: true, too_frequent: true, next: []};
        return {valid: true, too_frequent: false, next: [1766090000, 1766176400, 1766262800]};
      }
      case 'plugin:event|unlisten':
      case 'hide_panel':
      case 'plugin:window|set_size':
      case 'plugin:window|start_resize_dragging':
        return null;
      case 'get_shell_snapshot':
        return {schema_version: 1, visible: true, activity: {state: 'idle', stage: null}};
      case 'get_activity':
        if (window.backend.hold) {
          await new Promise((resolve) => { window.backend.release = resolve; });
          window.backend.hold = false;
        }
        return clone(window.backend.snapshot);
      case 'get_task':
        return clone(window.backend.tasks[args.taskId] ?? null);
      case 'subscribe_stream':
        streamId = args.stream.id;
        return streamId;
      case 'start_task':
        return window.backend.started;
      case 'cancel_task':
        return 'cancelling';
      case 'retry_task':
        if (window.backend.failRetry) throw 'retry_input_mismatch';
        return window.backend.started;
      case 'get_settings':
        return clone(window.backend.settings);
      case 'set_settings':
        window.backend.settings.settings = args.settings;
        return clone(window.backend.settings);
      case 'prepare_review':
        return clone(window.backend.plans.shift());
      case 'discard_review_plan':
        return null;
      case 'credential_status':
        return {saved: true};
      case 'save_credential':
      case 'delete_credential':
        return null;
      case 'list_conversations':
        return clone(window.backend.conversations);
      case 'get_chat_memory':
        return clone(window.backend.chatMemory?.[args.conversationId] ?? { excluded: false, summary: null });
      case 'set_chat_memory_excluded': {
        const all = window.backend.chatMemory ??= {};
        const status = all[args.conversationId] ??= { excluded: false, summary: null };
        status.excluded = args.excluded;
        return null;
      }
      case 'chat_embedding_enabled':
        return !!window.backend.embedding;
      case 'set_chat_embedding':
        window.backend.embedding = args.enabled;
        return null;
      case 'rename_conversation': {
        const found = window.backend.conversations.find((chat) => chat.id === args.conversationId);
        if (!found) throw 'not_found';
        const title = args.title.trim();
        if (!title || [...title].length > 200) throw 'invalid_input';
        found.title = title;
        return clone(found);
      }
      case 'search_conversations': {
        const normalize = (text) => text.normalize('NFD').replace(/\\p{M}/gu, '').toLowerCase();
        const query = normalize(args.query);
        const found = window.backend.conversations.flatMap((chat) => {
          const origin = {conversation_id: chat.id, title: chat.title};
          const messages = window.backend.messages[chat.id] ?? [];
          const matches = messages.filter((message) => normalize(message.content).includes(query))
            .map((message) => ({...origin, message_id: message.id, ordinal: message.ordinal}));
          if (normalize(chat.title).includes(query)) matches.push({...origin, message_id: null, ordinal: null});
          return matches;
        });
        return found.slice(args.offset, args.offset + args.limit);
      }
      case 'save_conversation_markdown':
        return true;
      case 'get_feedback':
        return [];
      case 'set_language':
        if (window.backend.failLanguage) throw 'storage';
        window.backend.language = args.language;
        return null;
      case 'get_language':
        return window.backend.language ?? null;
      case 'get_messages':
        if (window.backend.brokenMessages) throw 'storage';
        return clone(window.backend.messages[args.conversationId] ?? []);
      case 'create_conversation': {
        const conversation = {id: 'c' + ++window.backend.convSeq, title: args.title, created_at: '2026-12-17T10:00:00Z',
          approval: window.backend.orch?.default_approval ?? 'semi_automatic'};
        window.backend.conversations.unshift(conversation);
        return clone(conversation);
      }
      case 'append_message': {
        const list = window.backend.messages[args.conversationId] ?? (window.backend.messages[args.conversationId] = []);
        const message = {id: 'm' + ++window.backend.msgSeq, conversation_id: args.conversationId,
          ordinal: list.length + 1, role: 'user', content: args.content};
        if (args.images) {
          const images = args.images.map((data, i) => ({id: 'img' + i, mime: 'image/png'}));
          window.backend.sentImages = args.images;
          message.content = [args.content, '```boetos-images\\n' + JSON.stringify({images}) + '\\n```'].filter(Boolean).join('\\n\\n');
        }
        list.push(message);
        return clone(message);
      }
      case 'remote_manage': {
        const remote = (window.backend.remote ??= {enabled: false, running: false, pairing: {state: 'idle'}, devices: [], levels: []});
        const request = args.request;
        if (request.action === 'enable') {
          remote.enabled = remote.running = request.enabled;
          remote.pairing = {state: 'idle'};
        } else if (request.action === 'pair') {
          remote.pairing = {state: 'offered', qr_svg: '<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>', seconds_left: 120};
        } else if (request.action === 'cancel_pairing') {
          remote.pairing = {state: 'idle'};
        } else if (request.action === 'confirm') {
          if (request.accept) remote.devices.push({id: 'k1', name: remote.pairing.name, added_at: 1766000000});
          remote.pairing = {state: 'idle'};
        } else if (request.action === 'forget') {
          remote.devices = remote.devices.filter((d) => d.id !== request.id);
        } else if (request.action === 'reset_level') {
          remote.levels = remote.levels.filter((l) => l.chat !== request.chat);
        }
        return clone(remote);
      }
      case 'skill_manage': {
        const skills = window.backend.skills;
        if (args.request.action === 'install') {
          if (!args.request.instructions.trim()) throw 'invalid';
          skills.push({id: 'skill-' + (skills.length + 1), name: args.request.name.trim(), instructions: args.request.instructions, origin: 'user', approved: true});
        } else if (args.request.action === 'approve') {
          skills.find((s) => s.id === args.request.id).approved = true;
        } else if (args.request.action === 'remove') {
          const at = skills.findIndex((s) => s.id === args.request.id);
          if (at < 0) throw 'not_found';
          skills.splice(at, 1);
        } else if (args.request.action === 'edit') {
          const skill = skills.find((s) => s.id === args.request.id);
          skill.versions = [{version: 1, instructions: skill.instructions}];
          skill.instructions = args.request.instructions;
        }
        return clone(skills.map((s) => ({archived: false, versions: [], ...s})));
      }
      case 'reminder_list':
        window.backend.reminders ??= [
          {id: 1, text: 'Llamar al banco', at: 1766000000, lost: true},
          {id: 2, text: 'Trámite', at: 1896000000, lost: false},
        ];
        return window.backend.reminders.map(item => ({...item}));
      case 'reminder_remove':
        window.backend.reminders = window.backend.reminders.filter(item => item.id !== args.id);
        return null;
      case 'orchestra_run_steps': {
        return [
          {ordinal: 1, kind: 'model', text: 'Voy a buscar la información.', created_at: 1766000000},
          {ordinal: 2, kind: 'action', text: 'ListRuns', created_at: 1766000001},
          {ordinal: 3, kind: 'result', text: 'No hay ejecuciones.', created_at: 1766000002},
        ];
      }
      case 'orchestra_manage': {
        const o = (window.backend.orch ??= {
          agents: [
            {id: 'a-main', name: 'Boetos', role: 'main', system_prompt: 'Sos Boetos, el agente principal.', model: '', max_steps: 8, can_delegate: true, profile_id: ''},
            {id: 'a-inv', name: 'Investigador', role: 'sub', system_prompt: 'Buscás y resumís información.', model: '', max_steps: 6, can_delegate: false, profile_id: ''},
          ],
          triggers: [
            {id: 't-1', kind: 'hook', name: 'Analizar fallas', agent_id: 'a-main', agent_name: 'Boetos', prompt: 'Mirá por qué falló y proponé una skill.',
             cron: null, event: 'run_failed', approval: 'semi_automatic', enabled: true, approved: false, origin: 'agent', next_run_at: null, last_run_at: null},
            {id: 't-2', kind: 'schedule', name: 'Resumen diario', agent_id: 'a-inv', agent_name: 'Investigador', prompt: 'Resumí las novedades.',
             cron: '0 9 * * *', event: null, approval: 'automatic', enabled: true, approved: true, origin: 'user', next_run_at: 1766090000, last_run_at: null,
             last_skip_at: 1766000000, last_skip_reason: 'busy'},
          ],
          runs: [
            {id: 'r-1', agent_id: 'a-inv', agent_name: 'Investigador', parent_run_id: null, source: 'delegate', goal: 'Buscar tres ideas para el avatar',
             state: 'running', result: null, error: null, steps: 2, created_at: 1766000000, started_at: 1766000001, finished_at: null,
             provider: 'gemini', model: 'modelo-x', input_tokens: 12000, output_tokens: 345, tokens_estimated: true},
            {id: 'r-2', agent_id: 'a-main', agent_name: 'Boetos', parent_run_id: null, source: 'schedule', goal: 'Resumen diario',
             state: 'completed', result: 'Todo en orden.', error: null, steps: 1, created_at: 1765990000, started_at: 1765990001, finished_at: 1765990009,
             provider: 'openai', model: 'modelo-y', input_tokens: 800, output_tokens: 50, tokens_estimated: false},
            {id: 'r-3', agent_id: 'a-inv', agent_name: 'Investigador', parent_run_id: null, source: 'hook', goal: 'Revisar la falla',
             state: 'failed', result: null, error: 'run_tokens', steps: 1, created_at: 1765980000, started_at: 1765980001, finished_at: 1765980009,
             provider: null, model: null, input_tokens: 0, output_tokens: 0, tokens_estimated: false},
          ],
        });
        o.projects ??= [{id: 'p-1', name: 'Boetos', path: 'D:/PROYECTOS/Agente'}];
        const r = args.request;
        o.default_approval ??= 'semi_automatic';
        o.grants ??= [{key: 'remember', label: 'Guardar recuerdos'}];
        if (r.action === 'set_default_approval') o.default_approval = r.level;
        if (r.action === 'revoke_action_grant') o.grants = o.grants.filter((g) => g.key !== r.key);
        if (r.action === 'set_trigger_approval') o.triggers.find((x) => x.id === r.id).approval = r.level;
        if (r.action === 'add_project') {
          if (!(r.path.startsWith('/') || r.path[1] === ':')) throw 'invalid_path';
          o.projects.push({id: 'p-' + (o.projects.length + 1), name: r.name.trim(), path: r.path.trim()});
        } else if (r.action === 'remove_project') {
          o.projects = o.projects.filter((x) => x.id !== r.id);
        }
        if (r.action === 'save_agent') {
          const a = r.agent;
          if (!a.name.trim()) throw 'invalid';
          const at = o.agents.findIndex((x) => x.id === a.id);
          if (at >= 0) o.agents[at] = {...o.agents[at], ...a};
          else o.agents.push({...a, id: 'a-' + (o.agents.length + 1), role: 'sub'});
        } else if (r.action === 'delete_agent') {
          o.agents = o.agents.filter((x) => x.id !== r.id);
        } else if (r.action === 'create_trigger') {
          const t = r.trigger;
          o.triggers.push({...t, id: 't-' + (o.triggers.length + 1), agent_id: t.agent_id ?? 'a-main', agent_name: 'Boetos', enabled: true, approved: true, origin: 'user', next_run_at: null, last_run_at: null});
        } else if (r.action === 'set_trigger') {
          const t = o.triggers.find((x) => x.id === r.id);
          t.enabled = r.enabled; t.approved = t.approved || r.approve;
        } else if (r.action === 'delete_trigger') {
          o.triggers = o.triggers.filter((x) => x.id !== r.id);
        } else if (r.action === 'start_run') {
          const ag = o.agents.find((x) => x.id === r.agent_id);
          o.runs.unshift({id: 'r-' + (o.runs.length + 1), agent_id: ag.id, agent_name: ag.name, parent_run_id: null, source: 'delegate', goal: r.goal,
            state: 'running', result: null, error: null, steps: 0, created_at: 1766000100, started_at: 1766000101, finished_at: null,
            provider: null, model: null, input_tokens: 0, output_tokens: 0, tokens_estimated: false});
        } else if (r.action === 'cancel_run') {
          o.runs.find((x) => x.id === r.id).state = 'cancelled';
        }
        return clone({agents: o.agents, triggers: o.triggers, runs: o.runs, projects: o.projects, default_approval: o.default_approval, grants: o.grants, commands: o.commands ?? []});
      }      case 'client_log':
        return null;
      case 'memory_manage': {
        const m = (window.backend.memory ??= {
          items: [
            {id: 'm1', category: 'preference', title: 'Prefiere voseo', content: 'Hablarle con voseo rioplatense y sin vueltas.', origin: 'agent', source_conversation_id: 'c1', created_at: 1766000000, expires_at: null},
            {id: 'm2', category: 'project', title: 'Boetos usa Tauri', content: 'El shell es Tauri 2 con frontend Svelte.', origin: 'agent', source_conversation_id: null, created_at: 1766000000, expires_at: 1768592000},
            {id: 'm3', category: 'decision', title: 'Sin CI por ahora', content: 'Se valida en local hasta rehabilitar GitHub Actions.', origin: 'user', source_conversation_id: null, created_at: 1766000000, expires_at: null},
          ],
          links: [{from_id: 'm2', to_id: 'm3', relation: 'explica'}],
        });
        const r = args.request;
        if (r.action === 'add') {
          if (r.keep_days !== null && r.keep_days < 30) throw 'invalid';
          m.items.unshift({id: 'm' + (m.items.length + 1), category: r.category, title: r.title, content: r.content, origin: 'user', source_conversation_id: null,
                           created_at: 1766000100, expires_at: r.keep_days === null ? null : 1766000100 + r.keep_days * 86400});
        } else if (r.action === 'remove') {
          m.items = m.items.filter((x) => x.id !== r.id);
          m.links = m.links.filter((l) => l.from_id !== r.id && l.to_id !== r.id);
        } else if (r.action === 'set_keep') {
          const x = m.items.find((i) => i.id === r.id);
          x.expires_at = r.keep_days === null ? null : x.created_at + r.keep_days * 86400;
        } else if (r.action === 'link') {
          m.links.push({from_id: r.from_id, to_id: r.to_id, relation: r.relation});
        } else if (r.action === 'unlink') {
          m.links = m.links.filter((l) => !(l.from_id === r.from_id && l.to_id === r.to_id && l.relation === r.relation));
        }
        return clone(m);
      }
      case 'voice_get_config':
        return clone(window.backend.voice ??= {
          config: {language: 'es', speak_replies: false,
                   stt: {engine: 'openai', model: '', voice: '', base_url: '', executable: ''}, tts: {engine: 'system', model: '', voice: '', base_url: '', executable: ''}},
          stt_engines: [{id: 'gemini', label: 'Gemini', needs_credential: true, default_model: 'gemini-2.5-flash', default_voice: ''},
                        {id: 'openai', label: 'OpenAI', needs_credential: true, default_model: 'whisper-1', default_voice: ''},
                        {id: 'whisper-local', label: 'Whisper local (whisper.cpp)', needs_credential: false, default_model: '', default_voice: ''},
{id: 'system', label: 'Sistema (Windows)', needs_credential: false, default_model: '', default_voice: ''},
                        {id: 'web-speech', label: 'Web Speech API (navegador)', needs_credential: false, default_model: '', default_voice: ''}],
          tts_engines: [{id: 'gemini', label: 'Gemini', needs_credential: true, default_model: 'gemini-2.5-flash-preview-tts', default_voice: 'Kore'},
                        {id: 'openai', label: 'OpenAI', needs_credential: true, default_model: 'gpt-4o-mini-tts', default_voice: 'alloy'},
                        {id: 'system', label: 'Sistema', needs_credential: false, default_model: '', default_voice: ''}],
          credentials: [],
        });
      case 'voice_set_config': {
        const v = window.backend.voice;
        v.config = args.config;
        if (args.secret && !v.credentials.includes(args.engine)) v.credentials.push(args.engine);
        return clone(v);
      }
      case 'voice_delete_credential': {
        const v = window.backend.voice;
        v.credentials = v.credentials.filter((id) => id !== args.engine);
        return clone(v);
      }
      case 'voice_transcribe':
        window.lastTranscribe = args;
        if (window.backend.failTranscribe) throw window.backend.failTranscribe;
        return 'hola desde el micrófono';
      case 'voice_speak':
        return {kind: 'native'};
      case 'voice_speaking':
        return window.backend.speaking ?? null;
      case 'voice_stop':
        return null;
      case 'get_active_theme': {
        const b = window.backend.themes;
        return clone(b.list.find((x) => x.id === b.default));
      }
      case 'theme_manage': {
        const b = window.backend.themes;
        const r = args.request;
        if (r.action === 'set_default') {
          if (!b.list.some((x) => x.id === r.id)) throw 'invalid';
          b.default = r.id;
          window.mockEvent('theme_changed', null);
        } else if (r.action === 'delete') {
          const at = b.list.findIndex((x) => x.id === r.id);
          if (at < 0 || b.list[at].builtin) throw 'invalid';
          b.list.splice(at, 1);
          if (b.default === r.id) b.default = 'boetos-robot';
          window.mockEvent('theme_changed', null);
        }
        return clone({themes: b.list, default_id: b.default, warnings: b.warnings});
      }
      case 'get_limits':
        return {...(window.backend.limits ??= {max_minutes: 30, max_tokens: 1000000, keep_days: null})};
      case 'set_limits':
        if (window.backend.limitsFail) throw 'storage';
        return {...(window.backend.limits = args.limits)};
      case 'preview_retention':
        return args.days < 90 ? {tasks: 2, runs: 12, tool_calls: 5, workflow_runs: 3, reminders: 1} : {tasks: 0, runs: 0, tool_calls: 0, workflow_runs: 0, reminders: 0};
      case 'set_capture_exclusion':
        return null;
      case 'chat_vision':
        return window.backend.vision ?? 'yes';
      case 'get_chat_image':
        return 'data:image/png;base64,' + window.backend.sentImages[Number(args.id.slice(3))];
      case 'get_file_changes':
        if (args.setId !== 'fc-1') throw 'not_found';
        return clone(window.backend.fileSet ??= {id: 'fc-1', state: 'applied', command: true, files: [
          {path: 'src/a.txt', change: 'modified', folder: false, unsaved: false},
          {path: 'nuevo.txt', change: 'created', folder: false, unsaved: false}]});
      case 'get_file_change_diff':
        return ' uno\\n-dos\\n+2\\n';
      case 'restore_file_changes': {
        const set = window.backend.fileSet;
        if (args.mode === 'ask' && window.backend.fileConflict) return {set: clone(set), conflicts: ['src/a.txt'], failed: []};
        set.state = args.redo ? 'applied' : 'undone';
        return {set: clone(set), conflicts: [], failed: []};
      }
      case 'get_shortcuts':
        return clone(window.backend.shortcuts ??= [
          {action: 'panel', accelerator: 'CommandOrControl+Shift+Space', source: 'default', registered: true},
          {action: 'move', accelerator: 'CommandOrControl+Shift+Alt+Space', source: 'env', registered: true},
          {action: 'talk', accelerator: 'CommandOrControl+Shift+M', source: 'default', registered: true}]);
      case 'set_shortcut': {
        if (window.backend.shortcutFail) throw window.backend.shortcutFail;
        const item = window.backend.shortcuts.find((s) => s.action === args.action);
        item.accelerator = args.accelerator ?? 'CommandOrControl+Shift+Space';
        item.source = args.accelerator === undefined ? 'default' : 'custom';
        item.registered = item.accelerator !== '';
        return clone(window.backend.shortcuts);
      }
      case 'capture_shortcut':
        return null;
      case 'get_autostart':
        return !!window.backend.autostart;
      case 'set_autostart':
        window.backend.autostart = args.enabled;
        return args.enabled;
      case 'workflow_pauses': return window.backend.pauses ?? [];
      case 'workflow_answer': window.backend.pauses = []; window.mockEvent('workflow_changed', null); return null;
      case 'chat_get_config':
        return chatView();
      case 'chat_forget_key':
        window.backend.savedKeys = window.backend.savedKeys.filter((key) => key.kind !== args.kind);
        window.backend.chat.saved = false;
        return chatView();
      case 'pick_path':
        // El explorador del sistema: devuelve una carpeta o un archivo según el modo pedido.
        return args.mode === 'folder' ? 'D:\\\\trabajo\\\\elegida' : (args.extensions.includes('exe') ? 'C:\\\\whisper\\\\elegido.exe' : 'C:\\\\whisper\\\\elegido.bin');
      case 'chatgpt_get':
        return clone(window.backend.chatgpt);
      case 'chatgpt_login':
        // Con holdLogin el navegador «no vuelve» hasta que se cancela.
        if (window.backend.holdLogin) return new Promise((_, reject) => { window.backend.cancelLogin = () => reject('cancelled'); });
        Object.assign(window.backend.chatgpt, {connected: true, plan_enabled: true, registered: true, email: 'persona@example.com', show_welcome: true, revocation_unconfirmed: false});
        return clone(window.backend.chatgpt);
      case 'chatgpt_cancel':
        window.backend.cancelLogin?.();
        return null;
      case 'chatgpt_ack':
        window.backend.chatgpt.show_welcome = false;
        return clone(window.backend.chatgpt);
      case 'chatgpt_logout':
        Object.assign(window.backend.chatgpt, {connected: false, plan_enabled: false, show_welcome: false});
        return clone(window.backend.chatgpt);
      case 'chatgpt_open_usage':
        window.backend.usageOpened += 1;
        return null;
      case 'chat_set_config':
        window.backend.chat.config = args.config;
        if (args.secret) {
          window.backend.chat.saved = true;
          // Como el host: la clave queda atada al destino con el que se guardó.
          window.backend.savedKeys = window.backend.savedKeys.filter((key) => key.kind !== args.config.kind);
          window.backend.savedKeys.push({kind: args.config.kind, destination: new URL(args.config.base_url).origin});
        }
        return chatView();
      case 'chat_list_models':
        if (args.config.kind === 'chat_gpt') {
          if (!window.backend.chatgpt.connected) throw 'chatgpt_signed_out';
          return [{id: 'gpt-plan', display_name: 'GPT del plan'}, {id: 'gpt-mini', display_name: 'GPT mini'}];
        }
        if (!window.backend.chat.saved && args.config.kind !== 'ollama') throw 'auth_required';
        return clone(window.backend.chat.models);
      case 'chat_cancel':
        if (window.backend.chat.release) {
          window.backend.chat.stopped = true;
          if (!window.backend.chat.deferStop) window.backend.chat.release();
        }
        return null;
      case 'chat_repeat': {
        const list = window.backend.messages[args.conversationId];
        const previous = list.at(-1);
        if (previous.id !== args.previousId || !previous.reply_to) throw 'invalid_input';
        if (window.backend.chat.priorEffect && !args.confirmEffects) throw 'repeat_confirmation_required';
        const message = {id: 'm' + ++window.backend.msgSeq, conversation_id: args.conversationId,
          ordinal: list.length + 1, role: 'assistant', status: 'complete', reply_to: previous.reply_to,
          content: previous.status === 'complete' ? 'Versión regenerada.' : 'Respuesta reintentada.'};
        list.push(message);
        return clone(message);
      }
      case 'chat_reply': {
        if (!window.backend.chat.config) throw 'not_configured';
        if (window.backend.chat.proposal) {
          // Propuesta del agente: la primera vez la muestra; con la decisi\u00f3n, la comenta.
          const list = window.backend.messages[args.conversationId];
          const last = list[list.length - 1].content;
          const content = last.startsWith('```boetos-resolution') ? 'Hecho, gracias.'
            : 'Te propongo esto.\\n\\n' + [].concat(window.backend.chat.proposal)
                .map((p) => '```boetos-proposal\\n' + JSON.stringify(p) + '\\n```\\n\\n').join('') + '```boetos-change\\n'
              + JSON.stringify({id: 'ch-1', title: 'Sonidos', from: 'S\u00ed', to: 'No'}) + '\\n```';
          if (window.backend.chat.hold) {
            // La respuesta sigue abierta con las tarjetas ya a la vista.
            callbacks[args.fragments.id]({index: 0, message: {text: content}});
            await new Promise((resolve) => { window.backend.chat.release = resolve; });
          }
          const message = {id: 'm' + ++window.backend.msgSeq, conversation_id: args.conversationId,
            ordinal: list.length + 1, role: 'assistant', content};
          list.push(message);
          return clone(message);
        }
        if (window.backend.chat.ask) {
          // Bloque de preguntas (ask_user): la primera vez pregunta; con las respuestas, agradece.
          const list = window.backend.messages[args.conversationId];
          const last = list[list.length - 1].content;
          const content = last.startsWith('```boetos-answers') ? 'Gracias, con eso armo el plan.'
            : 'Necesito dos datos.\\n\\n```boetos-questions\\n'
              + JSON.stringify({...window.backend.chat.ask, id: 'qb-' + window.backend.msgSeq}) + '\\n```';
          const message = {id: 'm' + ++window.backend.msgSeq, conversation_id: args.conversationId,
            ordinal: list.length + 1, role: 'assistant', content};
          list.push(message);
          return clone(message);
        }
        callbacks[args.fragments.id]({index: 0, message: {text: 'Hola, '}});
        callbacks[args.fragments.id]({index: 1, message: {text: 'soy Boetos.'}});
        callbacks[args.fragments.id]({index: 2, message: {text: '\\n\\n> \\u2699 Listar agentes\\n\\n'}});
        if (window.backend.chat.hold) {
          await new Promise((resolve) => { window.backend.chat.release = resolve; });
          window.backend.chat.release = null;
        }
        if (window.backend.chat.broken) {
          callbacks[args.fragments.id]({index: 3, message: {text: '', detail: window.backend.chat.broken}});
        }
        const list = window.backend.messages[args.conversationId];
        const stopped = window.backend.chat.stopped;
        const failed = !stopped && window.backend.chat.broken;
        window.backend.chat.stopped = false;
        const message = {id: 'm' + ++window.backend.msgSeq, conversation_id: args.conversationId,
          ordinal: list.length + 1, role: 'assistant', reply_to: list.at(-1).id,
          status: stopped ? 'stopped' : failed ? 'failed' : 'complete',
          error_code: failed ? 'chat_blocked' : null,
          content: stopped || failed ? 'Hola, soy Boetos.' : 'Hola, soy Boetos.\\n\\n> \\u2699 Listar agentes\\n\\nListo.'};
        list.push(message);
        return clone(message);
      }
      case 'set_conversation_pinned': {
        const found = window.backend.conversations.find((c) => c.id === args.conversationId);
        found.pinned = args.pinned;
        return clone(found);
      }
      case 'set_conversation_project': {
        const found = window.backend.conversations.find((c) => c.id === args.conversationId);
        found.project_id = args.projectId;
        return clone(found);
      }
      case 'set_conversation_approval': {
        const found = window.backend.conversations.find((c) => c.id === args.conversationId);
        found.approval = args.level;
        return clone(found);
      }
      case 'delete_conversation':
        if (window.backend.busyDelete) throw 'busy';
        window.backend.conversations = window.backend.conversations.filter((c) => c.id !== args.conversationId);
        delete window.backend.messages[args.conversationId];
        return null;
      case 'attach_task':
        return null;
      // Perfiles y catálogo (los 9 comandos de profile_ipc.rs, mismo orden de validación).
      case 'list_profiles': {
        const state = window.backend.profiles;
        const now = window.profilesNow();
        // Los temporales vencidos se podan del listado y su id queda libre.
        const saved = state.saved.filter((p) => p.kind !== 'temporary' || p.expires_at > now);
        return {profiles: [...window.predefinedProfiles(), ...clone(saved)], options: clone(state.options)};
      }
      case 'create_profile': {
        const cleaned = window.cleanProfileInput(args.profile);
        if (cleaned.error) throw cleaned.error;
        const state = window.backend.profiles;
        if (state.saved.some((p) => p.id === cleaned.profile.id)) throw 'request_conflict';
        state.saved.push(cleaned.profile);
        return clone(cleaned.profile);
      }
      case 'update_profile': {
        const cleaned = window.cleanProfileInput(args.profile);
        if (cleaned.error) throw cleaned.error;
        if (cleaned.profile.id !== args.id) throw 'invalid_input';
        const state = window.backend.profiles;
        const existing = state.saved.find((p) => p.id === args.id);
        if (!existing) throw 'not_found';
        if (existing.kind !== cleaned.profile.kind) throw 'invalid_input';
        Object.assign(existing, cleaned.profile);
        return clone(existing);
      }
      case 'delete_profile': {
        if (!PID.test(args.id)) throw 'invalid_input';
        // Los predefinidos se derivan: existen pero no se borran.
        if (args.id.startsWith('predefined-')) throw 'invalid_input';
        const state = window.backend.profiles;
        const index = state.saved.findIndex((p) => p.id === args.id);
        if (index < 0) throw 'not_found';
        state.saved.splice(index, 1);
        // Al reutilizar el id, el nuevo titular no hereda asignaciones.
        state.assignments = state.assignments.filter((a) => a.profile_id !== args.id);
        return null;
      }
      case 'mcp_manage': {
        const m = window.backend.mcp ??= {isolation: true, servers: [], audit: []};
        const request = args.request;
        const profiles = window.backend.profiles;
        if (request.action === 'register') {
          m.servers.push({...request, id:'local-test', tools:[], sandbox:request.sandbox ?? null});
          profiles.items.push({id:'local-test', name:request.name, version:request.version, kind:'mcp_server', read_only:false});
        }
        if (request.action === 'isolate') {
          if (request.sandbox?.folders.some((f) => !f.path || f.path.includes('falta'))) throw 'bad_folder';
          m.servers.find((s) => s.id === request.id).sandbox = request.sandbox;
        }
        if (request.action === 'discover') {
          m.servers[0].tools = [{name:'echo',description:'Devuelve el texto recibido.',schema:'{"type":"object"}',descriptor:'exact',enabled:false}];
        }
        if (request.action === 'enable') {
          if (request.descriptor !== 'exact') throw 'stale';
          m.servers[0].tools[0].enabled = request.enabled;
        }
        if (request.action === 'remove') {
          m.servers = [];
          profiles.items = profiles.items.filter(i => i.id !== request.id);
          profiles.assignments = profiles.assignments.filter(a => a.item_id !== request.id);
        }
        return clone(m);
      }
      case 'mcp_run': {
        const m = window.backend.mcp;
        if (!m.servers[0].tools[0].enabled || !window.backend.profiles.assignments.some(
          a => a.item_id === args.itemId && a.profile_id === args.profileId)) throw 'denied';
        const token = crypto.randomUUID();
        const decision = new Promise(resolve => { window.pendingMcp = {token, resolve}; });
        args.preview.onmessage({...m.servers[0], token, profile_id:args.profileId, tool:args.tool, arguments:args.arguments});
        const approved = await decision;
        if (approved && window.holdMcp) {
          await new Promise(resolve => {window.releaseMcp = resolve;});
          m.audit.unshift({id:token,profile_id:args.profileId,item_id:args.itemId,version:'1.0',tool:args.tool,
            state:'revoked',approved,started_at:window.profilesNow()});
          throw 'denied';
        }
        m.audit.unshift({id:token,profile_id:args.profileId,item_id:args.itemId,version:'1.0',tool:args.tool,
          state: approved ? 'succeeded' : 'declined',approved,started_at:window.profilesNow()});
        if (!approved) throw 'declined';
        return {text:JSON.parse(args.arguments).text,is_error:false};
      }
      case 'mcp_respond':
        if (args.token !== window.pendingMcp?.token) throw 'stale';
        window.pendingMcp.resolve(args.approve);
        window.pendingMcp = null;
        return null;
      case 'proposal_resolve':
        if (args.id === 'pp-old') throw 'expired';
        if (args.id === 'pa-3') return {ok: false, text: 'No se pudo crear el chat.'};
        if (args.decision === 'reject') return {ok: true, text: 'Rechazada.'};
        return {ok: true, text: 'Servidor «x» registrado (id 7). No ofrece herramientas.'};
      case 'open_workflows':
        return null;
      case 'setting_undo':
        return {ok: true, text: 'Deshecho.'};
      case 'mcp_grants':
        window.backend.grants ??= [
          {item_id: 'srv', server: 'Docs', tool: 'buscar', skill: false, valid: true},
          {item_id: 'srv', server: 'Docs', tool: 'skill://guia/SKILL.md', skill: true, valid: true}];
        if (args.request.action === 'revoke') window.backend.grants = window.backend.grants
          .filter((g) => !(g.tool === args.request.tool && g.skill === args.request.skill));
        return clone(window.backend.grants);
      case 'briefing': {
        const view = window.backend.briefing ??= {settings: {enabled: false, time: '08:00', days: [true,true,true,true,true,true,true], reminders: true, chats: true, projects: true, automations: true, max_tokens: 20000}, preferences: [], tokens: 0};
        const request = args.request;
        if (request.op === 'save') view.settings = request.settings;
        if (request.op === 'react') view.preferences.push({topic: request.topic, liked: request.liked});
        if (request.op === 'forget') view.preferences = view.preferences.filter((p) => p.topic !== request.topic);
        return clone(view);
      }
      case 'lessons': {
        const lessons = window.backend.lessons ??= {settings: {review: false, auto_approve: false, daily_tokens: 20000}, calls: []};
        lessons.calls.push(args.request.op);
        if (args.request.op === 'save') lessons.settings = args.request.settings;
        return {settings: clone(lessons.settings), result: args.request.op === 'learn' ? 'nothing' : null};
      }
      case 'goal_get':
        return clone(window.backend.goal ?? null);
      case 'goal_save':
      case 'goal_control': {
        const goal = window.backend.goal ??= {command: '', checker: '', max_turns: 10, max_minutes: 30, max_tokens: 200000, state: 'paused', turns: 0, seconds: 0, tokens: 0, note: ''};
        if (command === 'goal_save') Object.assign(goal, {text: args.text, conditions: args.conditions});
        else goal.state = {start: 'active', pause: 'paused', cancel: 'cancelled'}[args.action];
        return clone(goal);
      }
      case 'computer_get':
      case 'computer_set': {
        const pc = window.backend.computer ??= {supported: true, enabled: false, programs: [], open: [{program: 'notepad', title: 'Sin título: Bloc de notas'}], log: []};
        if (command === 'computer_set') Object.assign(pc, {enabled: args.enabled, programs: args.programs});
        return clone(pc);
      }
      case 'observe_get':
      case 'observe_set':
      case 'observe_dismiss':
      case 'observe_clear': {
        const ob = window.backend.observe ??= {supported: true, enabled: false, paused: false, screen_text: false, excluded: [], recorded: [], total: 0,
          proposals: [{key: 'a', kind: 'sequence', steps: ['excel · Gastos', 'erp · Carga'], times: 3, when: [1798700000]}]};
        if (command === 'observe_set') Object.assign(ob, {enabled: args.enabled, paused: args.paused, screen_text: args.screenText, excluded: args.excluded});
        if (command === 'observe_dismiss') ob.proposals = ob.proposals.filter((p) => p.key !== args.key);
        if (command === 'observe_clear') ob.enabled = false;
        return clone({...ob, proposals: ob.enabled ? ob.proposals : []});
      }
      case 'contacts_manage': {
        const book = window.backend.contacts ??= {name: '', state: 'idle', invite: '', peer: '', code: '',
          contacts: [{id: 'b', name: 'Beto', linked: true, can_message: false, can_schedule: false}], messages: []};
        const q = args.request;
        if (q.action === 'permit') Object.assign(book.contacts[0], {can_message: q.messages, can_schedule: q.schedule});
        if (q.action === 'send') book.messages.push({contact: q.id, id: 'm1', outgoing: true, at: 1798700000, text: q.text, options: q.options, reply_to: null, choice: null, delivery: 'pending', reason: ''});
        return clone(book);
      }
      case 'browser_manage': {
        const web = window.backend.web ??= {supported: true, enabled: false, logins: [{origin: 'https://sitio.example', user: 'ana'}]};
        if (args.request.action === 'set_enabled') web.enabled = args.request.enabled;
        if (args.request.action === 'forget') web.logins = web.logins.filter((l) => l.origin !== args.request.origin);
        return clone(web);
      }
      case 'risk_reviews':
        return [{at: 1798700000, action: 'rm -rf .', braked: true, reason: 'Puede borrar mucho.'}];
      case 'ui_settings_get':
        return clone(window.backend.uiSettings ?? {});
      case 'ui_settings_set': {
        const patch = args.patch;
        const url = patch['web.search_url'];
        const settings = window.backend.uiSettings ??= {};
        if (typeof patch['chat_memory.allow_cloud'] === 'boolean')
          settings['chat_memory.allow_cloud'] = patch['chat_memory.allow_cloud'];
        if (typeof url !== 'string') return clone(settings);
        if (window.backend.webSaveFailure) throw 'storage';
        if (url) {
          const parsed = new URL(url);
          if (!['http:', 'https:'].includes(parsed.protocol) || parsed.username
              || parsed.password || parsed.search || parsed.hash) throw 'invalid';
        }
        settings['web.search_url'] = url;
        return clone(settings);
      }
      case 'list_catalog':
        return clone(window.backend.profiles.items);
      case 'effective_catalog_items': {
        window.ensureAssignable(args.profileId);
        const state = window.backend.profiles;
        return clone(state.items.filter((item) =>
          state.assignments.some((a) => a.profile_id === args.profileId && a.item_id === item.id)));
      }
      case 'assign_catalog_item': {
        window.ensureAssignable(args.profileId);
        if (!window.validItemId(args.itemId)) throw 'invalid_input';
        const state = window.backend.profiles;
        if (!state.items.some((i) => i.id === args.itemId)) throw 'not_found';
        // Idempotente: asignar dos veces no duplica.
        if (!state.assignments.some((a) => a.profile_id === args.profileId && a.item_id === args.itemId)) {
          state.assignments.push({profile_id: args.profileId, item_id: args.itemId});
        }
        return null;
      }
      case 'revoke_catalog_item': {
        window.releaseMcp?.();
        if (!PID.test(args.profileId) || !window.validItemId(args.itemId)) throw 'invalid_input';
        const state = window.backend.profiles;
        const before = state.assignments.length;
        state.assignments = state.assignments.filter(
          (a) => !(a.profile_id === args.profileId && a.item_id === args.itemId));
        return {revoked: state.assignments.length < before};
      }
      case 'revoke_catalog_item_everywhere': {
        if (!window.validItemId(args.itemId)) throw 'invalid_input';
        const state = window.backend.profiles;
        const before = state.assignments.length;
        state.assignments = state.assignments.filter((a) => a.item_id !== args.itemId);
        return {revoked: before - state.assignments.length};
      }
      default:
        return '__sin_simular__';
    }
  },
};
"""
NATIVE_MOCK = NATIVE_MOCK.replace("__THEMES__", json.dumps([THEME_ROBOT, THEME_ORANGE]))

page_errors: list[str] = []


def count(page, command):
    return page.evaluate("(c) => invocations.filter((i) => i.command === c).length", command)


def args_of(page, command, index=0):
    return page.evaluate("([c, n]) => invocations.filter((i) => i.command === c)[n].args", [command, index])


def limits_and_retention(page, shots):
    """Topes y retención en Ajustes › General: nada se borra sin ver cuánto y confirmarlo."""
    saves = lambda: page.evaluate("invocations.filter((i) => i.command === 'set_limits').length")
    keep = page.get_by_test_id("limit-keep")
    expect(keep).to_have_value("0")
    expect(page.get_by_test_id("limit-minutes")).to_have_value("30")
    page.get_by_test_id("limit-minutes").select_option("60")
    expect(page.get_by_test_id("limit-minutes")).to_be_enabled()
    assert args_of(page, "set_limits", 0)["limits"] == {"max_minutes": 60, "max_tokens": 1000000, "keep_days": None}

    # Cancelar no guarda nada y el selector vuelve a lo vigente.
    keep.select_option("30")
    expect(page.get_by_test_id("confirm-message")).to_contain_text("12 ejecuciones de agentes")
    page.screenshot(path=shots / "retention-confirm.png")
    page.get_by_test_id("confirm-no").click()
    expect(keep).to_have_value("0")
    assert saves() == 1

    keep.select_option("30")
    page.get_by_test_id("confirm-yes").click()
    expect(page.get_by_test_id("limits-done")).to_contain_text("30")
    expect(keep).to_have_value("30")
    assert args_of(page, "set_limits", 1)["limits"]["keep_days"] == 30
    page.get_by_test_id("limit-keep").scroll_into_view_if_needed()
    page.screenshot(path=shots / "limits.png")

    # Conservar más, o todo, no borra: no hace falta confirmar.
    keep.select_option("90")
    expect(page.get_by_test_id("limits-done")).to_contain_text("90")
    page.evaluate("window.backend.limitsFail = true")
    keep.select_option("0")
    expect(page.get_by_test_id("limits-error")).to_be_visible()
    expect(keep).to_have_value("90")
    page.evaluate("window.backend.limitsFail = false")
    keep.select_option("0")
    expect(page.get_by_test_id("limits-error")).to_have_count(0)
    expect(keep).to_have_value("0")


def wait_command(page, command, minimum=1):
    page.wait_for_function(
        "([c, n]) => invocations.filter((i) => i.command === c).length >= n", arg=[command, minimum])


def settings_tab(page, tab):
    """Abre Ajustes (si no lo está) en la pestaña indicada."""
    gear = page.get_by_test_id("panel:tab-settings")
    if gear.get_attribute("aria-pressed") != "true":
        gear.click()
        expect(gear).to_have_attribute("aria-pressed", "true")
    page.get_by_test_id(f"settings-tab-{tab}").click()


def shortcut_settings(page, shots):
    """Captura un atajo, explica un conflicto, lo quita, lo restaura y avisa de uno sin registrar."""
    row = page.get_by_test_id("shortcut-panel")
    keys = row.get_by_role("button").first
    expect(keys).to_contain_text("Espacio")
    expect(page.get_by_test_id("shortcut-move").get_by_role("button").first).to_be_disabled()
    expect(page.get_by_test_id("shortcut-move")).to_contain_text("variable de entorno")

    # Escape sale sin cambiar nada y sin cerrar el panel; Tab también sale de la captura.
    sent = len([i for i in page.evaluate("invocations") if i["command"] == "set_shortcut"])
    keys.click()
    expect(keys).to_contain_text("Apretá la combinación")
    keys.press("Escape")
    expect(keys).to_contain_text("Espacio")
    keys.click()
    keys.press("Tab")
    expect(keys).not_to_be_focused()
    expect(keys).to_contain_text("Espacio")
    assert len([i for i in page.evaluate("invocations") if i["command"] == "set_shortcut"]) == sent
    captured = [i["args"]["active"] for i in page.evaluate("invocations") if i["command"] == "capture_shortcut"]
    assert captured == [True, False, True, False], captured

    page.evaluate("window.backend.shortcutFail = 'busy'")
    keys.click()
    keys.press("Control+Alt+KeyB")
    expect(row.get_by_test_id("shortcut-error")).to_contain_text("ya usa esa combinación")
    expect(keys).to_contain_text("Espacio")
    page.screenshot(path=shots / "shortcuts-busy.png")

    page.evaluate("window.backend.shortcutFail = null")
    keys.click()
    keys.press("Control+Alt+KeyB")
    expect(keys).to_have_text("Ctrl+Alt+B")
    expect(row.get_by_test_id("shortcut-error")).to_have_count(0)
    assert args_of(page, "set_shortcut", sent + 1) == {"action": "panel", "accelerator": "Control+Alt+KeyB"}
    row.get_by_role("button", name="Quitar el atajo «Abrir el panel»").click()
    expect(keys).to_have_text("Sin asignar")
    row.get_by_role("button", name="Volver al atajo de fábrica de «Abrir el panel»").click()
    expect(keys).to_contain_text("Espacio")

    # Uno que el sistema no dio se ve en Ajustes y, fuera de ellos, en el panel.
    page.evaluate("window.backend.shortcuts[2].registered = false")
    settings_tab(page, "devices")
    settings_tab(page, "system")
    expect(page.get_by_test_id("shortcut-unregistered-talk")).to_be_visible()
    chat_view(page)
    expect(page.get_by_test_id("panel:shortcut-warning")).to_be_visible()
    page.get_by_test_id("panel:shortcut-warning").get_by_role("button").click()
    expect(page.get_by_test_id("shortcut-unregistered-talk")).to_be_visible()
    page.evaluate("window.backend.shortcuts[2].registered = true")
    settings_tab(page, "devices")
    settings_tab(page, "system")
    expect(page.get_by_test_id("shortcut-unregistered-talk")).to_have_count(0)


def web_settings_and_sources(browser):
    """Persiste o apaga la instancia y muestra la consulta y las fuentes del anfitrión."""
    address = "http://127.0.0.1:8888/searxng"
    source = "https://fake.invalid/noticia"
    proposal = {"id": "pa-web", "kind": "action", "title": "Buscar en SearXNG",
                "rows": [{"label": "Búsqueda", "value": "mar & viento"},
                         {"label": "Instancia SearXNG", "value": address}],
                "buttons": ["once", "reject"], "warning": "", "secrets": []}
    content = ("```boetos-proposal\n" + json.dumps(proposal) + "\n```\n\n"
               "```boetos-sources\n" + json.dumps([source]) + "\n```")
    conversations = [{"id": "c1", "title": "Web", "approval": "manual",
                      "created_at": "2026-12-30T10:00:00Z", "updated_at": "2026-12-30T10:00:00Z"}]
    messages = {"c1": [{"id": "m1", "conversation_id": "c1", "role": "assistant", "ordinal": 1,
                        "content": content, "created_at": "2026-12-30T10:00:00Z"}]}
    page = native_panel(browser, snapshot_of(0), conversations=conversations, messages=messages, view=None)
    card = page.get_by_test_id("proposal:card")
    expect(card).to_contain_text("mar & viento")
    expect(card).to_contain_text(address)
    expect(page.get_by_test_id("proposal:always")).to_have_count(0)
    sources = page.get_by_test_id("web-sources")
    expect(sources).to_contain_text("Páginas leídas")
    expect(sources.get_by_role("listitem")).to_have_text(source)
    expect(sources.get_by_role("link")).to_have_count(0)

    settings_tab(page, "web")
    current = page.get_by_test_id("web-service-current")
    expect(current).to_have_text("Búsqueda apagada.")
    field = page.get_by_label("Dirección de tu instancia SearXNG (HTTP o HTTPS)")
    field.fill(address)
    page.get_by_role("button", name="Guardar y activar").click()
    expect(current).to_contain_text(address)
    settings_tab(page, "system")
    settings_tab(page, "web")
    expect(field).to_have_value(address)
    field.fill("http://127.0.0.1:8889")
    field.press("Enter")
    expect(current).to_contain_text("8889")
    page.evaluate("window.backend.webSaveFailure = true")
    page.get_by_role("button", name="Apagar búsqueda").click()
    expect(page.locator("#web-service-status")).to_contain_text("Sigue vigente el ajuste anterior.")
    expect(current).to_contain_text("8889")
    page.evaluate("window.backend.webSaveFailure = false")
    page.get_by_role("button", name="Apagar búsqueda").click()
    expect(current).to_have_text("Búsqueda apagada.")
    expect(field).to_have_value("")
    page.context.close()


def cross_chat_memory(browser):
    """Shows the real source, its date, the digest, and the two opt-in choices."""
    now = "2026-12-31T10:00:00Z"
    old = "2026-05-14T14:00:00Z"
    chats = [{"id": "now", "title": "Actual", "created_at": now, "updated_at": now},
             {"id": "old", "title": "Viaje de mayo", "created_at": old, "updated_at": old}]
    source = {"conversation_id": "old", "title": "Viaje de mayo", "message_id": "original",
              "created_at": old, "external": True, "excerpt": "<b>Viaje en barco</b>"}
    messages = {
        "now": [{"id": "answer", "conversation_id": "now", "role": "assistant", "ordinal": 1,
                 "content": "Viaje en barco.\n\n```boetos-chat-memory\n" + json.dumps([source]) + "\n```",
                 "created_at": now}],
        "old": [{"id": "original", "conversation_id": "old", "role": "user", "ordinal": 1,
                 "content": "Viaje en barco", "created_at": old}],
    }
    page = native_panel(browser, snapshot_of(0), conversations=chats, messages=messages, view=None)
    sources = page.get_by_test_id("chat-memory:sources")
    sources.locator("summary").click()
    expect(sources).to_contain_text("2026-05-14")
    expect(sources).to_contain_text("Puede incluir datos externos")
    expect(sources.locator("blockquote")).to_have_text("<b>Viaje en barco</b>")
    sources.get_by_role("button", name="Viaje de mayo").click()
    expect(page.locator("#chat-message-original")).to_be_focused()
    page.evaluate("window.backend.chatMemory = { old: { excluded: false, summary: 'Decisión al comienzo' } }")
    page.get_by_test_id("chat-memory").click()
    expect(page.get_by_text("Decisión al comienzo")).to_be_visible()
    exclude = page.get_by_role("checkbox", name="No usar este chat en otros")
    expect(exclude).not_to_be_checked()
    exclude.click()
    expect(exclude).to_be_checked()
    assert args_of(page, "set_chat_memory_excluded") == {"conversationId": "old", "excluded": True}
    page.get_by_test_id("chat-memory-close").click()

    settings_tab(page, "memory")
    cloud = page.get_by_role("checkbox", name="Permitir que el proveedor de chat externo", exact=False)
    expect(cloud).not_to_be_checked()
    page.get_by_role("button", name="Descargar y activar búsqueda por significado").click()
    expect(page.get_by_role("button", name="Desactivar búsqueda por significado")).to_be_enabled()
    assert args_of(page, "set_chat_embedding") == {"enabled": True}
    cloud.click()
    expect(cloud).to_be_checked()
    page.context.close()


def file_changes(browser, shots):
    """La respuesta lista los archivos, muestra la diferencia, deshace, rehace y pregunta antes de pisar."""
    block = {"id": "fc-1", "command": True, "more": 0,
             "files": [{"path": "src/a.txt", "change": "modified", "folder": False, "unsaved": False}]}
    gone = {**block, "id": "fc-9"}
    fence = lambda value: "```boetos-files\n" + json.dumps(value) + "\n```"
    conversations = [{"id": "c1", "title": "Proyecto", "created_at": "2026-12-30T10:00:00Z", "updated_at": "2026-12-30T10:00:00Z"}]
    messages = {"c1": [
        {"id": "m1", "conversation_id": "c1", "role": "user", "content": "cambialo", "created_at": "2026-12-30T10:00:00Z"},
        {"id": "m2", "conversation_id": "c1", "role": "assistant", "content": f"Listo.\n\n{fence(block)}\n\n{fence(gone)}",
         "created_at": "2026-12-30T10:00:01Z"}]}
    page = native_panel(browser, snapshot_of(0), conversations=conversations, messages=messages, view=None)
    card = page.get_by_test_id("files").first
    expect(card).to_contain_text("src/a.txt")
    expect(card).to_contain_text("fuera de la carpeta")
    expect(page.get_by_test_id("files").nth(1).get_by_test_id("files:gone")).to_be_visible()
    card.get_by_role("button", name="src/a.txt").click()
    expect(card.get_by_test_id("files:diff")).to_contain_text("+2")

    card.get_by_test_id("files:restore").click()
    expect(card.get_by_test_id("files:undone")).to_be_visible()
    expect(card.get_by_test_id("files:restore")).to_have_text("Rehacer")
    card.get_by_test_id("files:restore").click()
    expect(card.get_by_test_id("files:undone")).to_have_count(0)

    page.evaluate("window.backend.fileConflict = true")
    card.get_by_test_id("files:restore").click()
    expect(card.get_by_test_id("files:conflicts")).to_contain_text("src/a.txt")
    expect(card.get_by_test_id("files:undone")).to_have_count(0)
    page.screenshot(path=shots / "file-changes.png")
    card.get_by_test_id("files:keep").click()
    expect(card.get_by_test_id("files:undone")).to_be_visible()
    assert args_of(page, "restore_file_changes", 3) == {"setId": "fc-1", "redo": False, "mode": "keep"}
    page.context.close()


def image_attachments(browser, shots):
    """Elige y pega una imagen, la ve, la quita, avisa si el modelo no las admite y la envía."""
    conversations = [{"id": "c1", "title": "Fotos", "created_at": "2026-12-30T10:00:00Z", "updated_at": "2026-12-30T10:00:00Z"}]
    page = native_panel(browser, snapshot_of(0), conversations=conversations, messages={"c1": [{"id": "pide", "conversation_id": "c1", "ordinal": 1,
        "role": "assistant", "content": '```boetos-capture\n{"reason":"Leer el error"}\n```'}]}, view=None)
    strip = page.get_by_test_id("panel:attachments")
    paste = """async () => {
        const canvas = Object.assign(document.createElement('canvas'), {width: 3000, height: 20});
        canvas.getContext('2d').fillRect(0, 0, 10, 10);
        const blob = await new Promise((done) => canvas.toBlob(done));
        const data = new DataTransfer();
        data.items.add(new File([blob], 'captura.png', {type: 'image/png'}));
        document.querySelector('#chat-input').dispatchEvent(new ClipboardEvent('paste', {clipboardData: data, bubbles: true, cancelable: true}));
    }"""
    page.evaluate(paste)
    expect(strip.locator("img")).to_have_count(1)
    assert strip.locator("img").evaluate("(img) => img.naturalWidth") == 2048
    strip.get_by_role("button", name="Quitar la imagen 1").click()
    expect(strip).to_have_count(0)

    page.evaluate("window.backend.vision = 'no'")
    page.evaluate(paste)
    expect(page.get_by_test_id("panel:vision")).to_contain_text("no admite imágenes")
    expect(page.get_by_test_id("panel:chat-send")).to_be_disabled()
    strip.get_by_role("button", name="Quitar la imagen 1").click()

    page.evaluate("window.backend.vision = 'yes'")
    png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
    page.get_by_test_id("panel:attach-input").set_input_files({"name": "foto.png", "mimeType": "image/png", "buffer": png})
    expect(strip.locator("img")).to_have_count(1)
    page.screenshot(path=shots / "attachments.png")
    page.get_by_test_id("panel:chat-send").click()
    expect(strip).to_have_count(0)
    expect(page.get_by_test_id("panel:message-image")).to_have_count(1)
    assert len(args_of(page, "append_message", 0)["images"]) == 1
    page.get_by_role("button", name="Adjuntar de nuevo").click()
    expect(strip.locator("img")).to_have_count(1)
    strip.get_by_role("button", name="Quitar la imagen 1").click()

    # La captura usa el selector del sistema: acá la fuente es un lienzo.
    page.evaluate("""() => {
        const canvas = Object.assign(document.createElement('canvas'), {width: 400, height: 200});
        const paint = () => { canvas.getContext('2d').fillRect(0, 0, 400, 200); requestAnimationFrame(paint); };
        paint();
        window.screenStream = () => canvas.captureStream();
        navigator.mediaDevices.getDisplayMedia = async () => window.screenStream();
    }""")
    page.get_by_test_id("panel:capture-screen").click()
    dialog = page.get_by_test_id("panel:capture")
    shot = dialog.get_by_test_id("panel:capture-shot")
    expect(dialog).to_be_visible()
    box = shot.bounding_box()
    page.mouse.move(box["x"], box["y"])
    page.mouse.down()
    page.mouse.move(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
    page.mouse.up()
    expect(dialog.get_by_test_id("panel:capture-area")).to_be_visible()
    page.screenshot(path=shots / "capture.png")
    dialog.get_by_test_id("panel:capture-attach").click()
    expect(dialog).to_have_count(0)
    expect(strip.locator("img")).to_have_count(1)
    assert strip.locator("img").evaluate("(img) => [img.naturalWidth, img.naturalHeight]") == [200, 100]
    calls = [i["args"]["active"] for i in page.evaluate("invocations") if i["command"] == "set_capture_exclusion"]
    assert calls == [True, False], calls
    strip.get_by_role("button", name="Quitar la imagen 1").click()

    # El pedido del agente no captura nada hasta que la persona toca el botón.
    request = page.get_by_test_id("panel:capture-request")
    expect(request).to_contain_text("Leer el error")
    expect(page.get_by_test_id("panel:capture")).to_have_count(0)
    request.get_by_role("button", name="Mirá mi pantalla").click()
    expect(page.get_by_test_id("panel:capture")).to_be_visible()
    page.context.close()


def risk_review(browser):
    """El revisor de riesgos se puede ver en Ajustes."""
    page = native_panel(browser, snapshot_of(0), view=None)
    settings_tab(page, "agents")
    page.get_by_text("Qué revisó").click()
    expect(page.get_by_test_id("risk-log")).to_contain_text("rm -rf .")
    # Usar la PC: apagado de fábrica y se autoriza por programa.
    switch = page.get_by_test_id("computer-enabled")
    expect(switch).not_to_be_checked()
    switch.check()
    page.get_by_test_id("computer-add").select_option("notepad")
    page.get_by_role("button", name="Autorizar").click()
    expect(page.get_by_role("button", name="Quitar notepad")).to_be_visible()
    # Contactos: sin permisos de fábrica y nada sale sin mostrar antes el texto exacto.
    person = page.get_by_test_id("contacts-person")
    expect(page.get_by_test_id("contacts-messages")).not_to_be_checked()
    person.locator("summary").click()
    page.get_by_test_id("contacts-text").fill("¿Nos vemos?")
    page.get_by_test_id("contacts-options").fill("lunes 10\nmartes 15")
    page.get_by_test_id("contacts-review").click()
    expect(page.get_by_test_id("contacts-preview")).to_contain_text("martes 15")
    expect(page.get_by_test_id("contacts-message")).to_have_count(0)
    page.get_by_test_id("contacts-send").click()
    expect(page.get_by_test_id("contacts-message")).to_contain_text("¿Nos vemos?")
    # Navegador: apagado de fábrica; las claves guardadas solo se listan y se borran.
    expect(page.get_by_test_id("browser-enabled")).not_to_be_checked()
    expect(page.get_by_test_id("browser-login")).to_contain_text("https://sitio.example · ana")
    page.get_by_test_id("browser-login").get_by_role("button", name="Borrar clave").click()
    expect(page.get_by_test_id("browser-login")).to_have_count(0)
    # Observación: apagada de fábrica; la propuesta queda escrita en el chat, no se envía sola.
    page.get_by_test_id("observe-enabled").check()
    proposal = page.get_by_test_id("observe-proposal")
    expect(proposal).to_contain_text("3 veces")
    proposal.get_by_role("button", name="Ver el pedido en el chat").click()
    expect(page.locator("#chat-input")).to_have_value("Repetí 3 veces estos pasos: excel · Gastos → erp · Carga. Proponeme un workflow que lo automatice.")
    page.context.close()


def chat_goal(browser, shots):
    """Un objetivo se escribe, se pone en marcha, se pausa y se cancela desde la barra del chat."""
    chat = {"id": "c1", "title": "Pruebas", "created_at": "2026-12-30T10:00:00Z", "updated_at": "2026-12-30T10:00:00Z"}
    page = native_panel(browser, snapshot_of(0), conversations=[chat], messages={"c1": []}, view=None)
    goal = page.get_by_test_id("goal")
    dialog = page.get_by_test_id("goal-dialog")
    # Nada fijo arriba: la conversación empieza donde empieza el chat.
    assert page.evaluate("document.querySelector('.messages-scroll').getBoundingClientRect().top - document.querySelector('.chat').getBoundingClientRect().top") < 2
    expect(dialog).to_be_hidden()
    goal.click()
    expect(dialog).to_contain_text("hasta lograr lo que le pidas")
    text = dialog.get_by_label("Qué querés lograr")
    expect(text).to_be_focused()
    start = dialog.get_by_role("button", name="Empezar")
    expect(start).to_be_disabled()
    text.fill("que pasen las pruebas")
    dialog.locator("summary").click()
    expect(dialog.get_by_label("Comando que tiene que pasar")).to_have_count(0)
    turns = dialog.get_by_label("Vueltas (hasta 50)")
    turns.fill("99")
    expect(dialog.get_by_role("alert")).to_contain_text("Revisá el objetivo y los topes")
    expect(start).to_be_disabled()
    turns.fill("10")
    page.wait_for_timeout(250)
    page.screenshot(path=shots / "chat-goal.png")
    # Cerrar sin guardar no pierde lo escrito, con Escape o con un clic afuera.
    page.keyboard.press("Escape")
    expect(dialog).to_be_hidden()
    expect(goal).to_be_focused()
    goal.click()
    page.mouse.click(4, 4)
    expect(dialog).to_be_hidden()
    goal.click()
    expect(text).to_have_value("que pasen las pruebas")
    start.click()
    expect(goal).to_contain_text("En curso")
    dialog.get_by_role("button", name="Pausar").click()
    expect(goal).to_contain_text("Pausado")
    dialog.get_by_role("button", name="Cancelar objetivo").click()
    expect(goal).to_have_text("Objetivo")
    page.context.close()


def failed_reply_says_why(browser, shots):
    """Una respuesta que falló sin texto dice el motivo en su lugar, también al abrir el chat de nuevo."""
    chat = {"id": "c1", "title": "Gastos", "created_at": "2026-12-30T10:00:00Z", "updated_at": "2026-12-30T10:00:00Z"}
    messages = [{"id": "q", "conversation_id": "c1", "ordinal": 1, "role": "user", "content": "Un pedido", "status": "complete"},
                *({"id": f"a{n}", "conversation_id": "c1", "ordinal": 1 + n, "role": "assistant", "content": "", "status": "failed",
                   "reply_to": "q", "error_code": "chat_empty_reply"} for n in (1, 2))]
    for width in (900, 320):
        page = native_panel(browser, snapshot_of(0), conversations=[chat], messages={"c1": messages}, view=None)
        page.set_viewport_size({"width": width, "height": 640})
        reply = page.locator(".messages > li").last
        expect(reply.get_by_test_id("panel:reply-failure")).to_contain_text("El modelo devolvió una respuesta vacía")
        expect(reply.locator(".content")).to_have_count(0)
        expect(page.get_by_text("El modelo devolvió una respuesta vacía")).to_have_count(1)
        expect(reply).to_contain_text("Versión 2 de 2")
        expect(reply.get_by_role("button", name="Versión siguiente")).to_be_disabled()
        assert page.evaluate("document.querySelector('.chat-approval').scrollWidth <= document.querySelector('.chat-approval').clientWidth")
        page.screenshot(path=shots / f"chat-failed-{width}.png")
        page.get_by_test_id("chat-memory").click()
        expect(page.get_by_test_id("chat-memory-dialog")).to_be_visible()
        page.wait_for_timeout(250)
        page.screenshot(path=shots / f"chat-memory-{width}.png")
        page.get_by_test_id("chat-memory-close").click()
        reply.get_by_role("button", name="Cambiar de modelo").click()
        expect(page.get_by_test_id("settings-tab-provider")).to_have_attribute("aria-selected", "true")
        page.context.close()


def morning_briefing(browser):
    """Las tarjetas del resumen en los dos idiomas, las reacciones y sus preferencias."""
    chat = {"id": "c1", "title": "Resumen", "created_at": "2026-12-30T10:00:00Z", "updated_at": "2026-12-30T10:00:00Z"}
    block = '```boetos-briefing\n' + json.dumps({"tokens": 321, "cards": [
        {"title": "La luz", "body": "Vence hoy", "topic": "pagos", "origin": "Recordatorio"}]}) + '\n```'
    message = {"id": "b1", "conversation_id": "c1", "ordinal": 1, "role": "assistant", "content": block}
    for language, useless, follow, draft in (("es", "No me sirve", "Seguir", "Sobre «La luz»: "), ("en", "Not useful", "Follow up", "About “La luz”: ")):
        page = native_panel(browser, snapshot_of(0), conversations=[chat], messages={"c1": [message]}, view=None)
        if language == "en":
            settings_tab(page, "system")
            page.get_by_role("combobox", name="Idioma").select_option("en")
            page.get_by_test_id("panel:tab-settings").click()
        cards = page.get_by_test_id("briefing-cards")
        expect(cards).to_contain_text("Recordatorio")
        cards.get_by_role("button", name=useless).click()
        cards.get_by_role("button", name=follow).click()
        expect(page.locator("#chat-input")).to_have_value(draft)
        settings_tab(page, "triggers")
        expect(page.get_by_test_id("briefing-preferences")).to_contain_text("pagos")
        page.get_by_test_id("briefing-preferences").get_by_role("button").click()
        expect(page.get_by_test_id("briefing-preferences")).to_have_count(0)
        page.context.close()


def chat_lesson(browser):
    """«Aprender de este chat», en Memoria, y la tarjeta «Aprendí…», que se puede aprobar y deshacer."""
    chat = {"id": "c1", "title": "Fechas", "created_at": "2026-12-30T10:00:00Z", "updated_at": "2026-12-30T10:00:00Z"}
    block = '```boetos-lesson\n' + json.dumps({"skill": "s1", "name": "Fechas", "instructions": "Escribí día/mes/año.",
        "previous": None, "pending": True}) + '\n```'
    message = {"id": "l1", "conversation_id": "c1", "ordinal": 1, "role": "assistant", "content": block}
    page = native_panel(browser, snapshot_of(0), conversations=[chat], messages={"c1": [message]}, view=None)
    page.get_by_test_id("chat-memory").click()
    page.get_by_role("button", name="Buscar una lección").click()
    expect(page.get_by_text("No hay nada nuevo para aprender.")).to_be_visible()
    page.get_by_test_id("chat-memory-close").click()
    card = page.get_by_test_id("lesson-card")
    expect(card).to_contain_text("Escribí día/mes/año.")
    card.get_by_role("button", name="Aprobar").click()
    expect(card).to_contain_text("Aprobada")
    card.get_by_role("button", name="Deshacer").click()
    expect(card).to_contain_text("Deshecha")
    assert page.evaluate("window.backend.lessons.calls") == ["learn", "approve", "undo"]
    page.context.close()


def chat_widgets(browser):
    """Gráfico, tabla y formulario del agente: teclado, tema y un intento de imitar una aprobación."""
    chat = {"id": "c1", "title": "Planes", "created_at": "2026-12-30T10:00:00Z", "updated_at": "2026-12-30T10:00:00Z"}
    def block(value):
        return '```boetos-widget\n' + json.dumps(value) + '\n```'
    content = "\n".join([
        block({"type": "table", "title": "Aprobar esta acción", "columns": ["Plan", "Precio"], "rows": [["B", 20], ["A", 10]]}),
        block({"type": "form", "title": "Cuota", "fields": [{"label": "Meses", "kind": "number", "value": 12}], "message": "Calculá {1} cuotas"}),
        block({"type": "bar", "title": "<img src=x onerror=window.pwned=1>", "labels": ["A"], "series": [{"name": "x", "values": [3]}]}),
        block({"type": "html", "title": "no"}),
    ])
    message = {"id": "w1", "conversation_id": "c1", "ordinal": 1, "role": "assistant", "content": content}
    page = native_panel(browser, snapshot_of(0), conversations=[chat], messages={"c1": [message]}, view=None)
    widgets = page.get_by_test_id("widget")
    expect(widgets).to_have_count(3)
    for index in range(3):
        expect(widgets.nth(index)).to_contain_text("Contenido del agente")
    expect(page.get_by_text("No se pudo mostrar este componente.")).to_be_visible()
    assert page.evaluate("window.pwned") is None
    assert widgets.nth(2).locator("img").count() == 0
    header = widgets.nth(0).get_by_role("button", name="Precio")
    header.focus()
    page.keyboard.press("Enter")
    expect(widgets.nth(0).locator("tbody tr").first).to_contain_text("A")
    widgets.nth(1).get_by_label("Meses").fill("6")
    page.keyboard.press("Enter")
    expect(page.locator("#chat-input")).to_have_value("Calculá 6 cuotas")
    assert not any(call["command"] == "proposal_resolve" for call in page.evaluate("window.invocations"))
    page.context.close()


def chat_view(page):
    """Vuelve a la conversación si estaba en Ajustes."""
    gear = page.get_by_test_id("panel:tab-settings")
    if gear.get_attribute("aria-pressed") == "true":
        gear.click()
        expect(gear).to_have_attribute("aria-pressed", "false")

def native_panel(browser, snapshot, tasks=None, hold=False, plans=None, conversations=None,
                 messages=None, busy_delete=False, view="review"):
    context = browser.new_context(viewport={"width": 848, "height": 698})
    mock_host(context, NATIVE_MOCK, "panel")
    context.add_init_script(
        f"window.backend.snapshot = {json.dumps(snapshot)};"
        f"window.backend.tasks = {json.dumps(tasks or {})};"
        f"window.backend.hold = {json.dumps(hold)};"
        f"window.backend.plans = {json.dumps(plans or [])};"
        f"window.backend.conversations = {json.dumps(conversations or [])};"
        f"window.backend.messages = {json.dumps(messages or {})};"
        f"window.backend.convSeq = {json.dumps(len(conversations or []))};"
        f"window.backend.msgSeq = {json.dumps(sum(len(v) for v in (messages or {}).values()))};"
        f"window.backend.busyDelete = {json.dumps(busy_delete)};"
    )
    page = context.new_page()
    page.on("pageerror", lambda error: page_errors.append(str(error)))
    page.goto(f"{origin}/panel.html", wait_until="networkidle")
    # La revisión de diffs vive en Ajustes: las pruebas de tareas parten de ahí; el chat, de iew=None.
    if view:
        settings_tab(page, view)
    return page


def snapshot_of(cursor, *tasks):
    return {"schema_version": 1, "cursor": cursor, "tasks": list(tasks)}


def task(id, objective, *attempts):
    return {"id": id, "objective": objective, "created_at": "2026-12-17T10:00:00Z", "attempts": list(attempts)}


def attempt(id, number, state, stage=None, **extra):
    return {
        "id": id, "number": number, "state": state, "stage": stage, "error_code": None, "result": None,
        "metadata": {"provider_id": None, "model": None, "prompt_version": None, "params": None,
                     "input_tokens": None, "output_tokens": None, "first_token_ms": None, "duration_ms": None},
        "created_at": f"2026-12-17T10:00:0{number}Z", "ended_at": None, **extra,
    }


def result(summary):
    return {"output_schema_version": 1, "summary": summary, "result": {}, "references": [], "validation": {}, "omissions": []}


def plan(plan_id, kind="local", endpoint="http://127.0.0.1:11434/v1/chat/completions", omissions=None):
    return {
        "plan_id": plan_id, "expires_in_secs": 600, "provider": "demo", "model": "m1", "prompt_version": "review-v1",
        "destination": {"kind": kind, "endpoint": endpoint}, "context_window": 32000,
        "groups": [{"index": 0, "estimated_tokens": 120, "files": [
            {"id": "F1", "path": "src/a.rs", "change": "modified", "added_lines": 3, "removed_lines": 1,
             "truncated": True, "from_path": None}]}],
        "omissions": omissions or [], "estimated_tokens": 120,
        "task_input": {"objective": "Revisar el diff", "payload": {"plan_id": plan_id}, "retry_key": "diff-1"},
    }


LOCK = {"path": "Cargo.lock", "reason": "lockfile", "reference": None}
SECRET = "sk-secret-123"

def fake_microphone(path: Path) -> Path:
    """Micrófono de prueba determinista: 0,8 s de tono y 6 s de silencio, en bucle."""
    import math, struct, wave
    rate = 16000
    frames = b"".join(
        struct.pack("<h", int(12000 * math.sin(2 * math.pi * 440 * i / rate)) if i < 0.8 * rate else 0)
        for i in range(int(6.8 * rate)))
    with wave.open(str(path), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(rate)
        out.writeframes(frames)
    return path


with sync_playwright() as playwright:
    mic_file = fake_microphone(Path(tempfile.mkdtemp(prefix="boetos-mic-")) / "voice.wav")
    browser = playwright.chromium.launch(channel="msedge", headless=True, args=[
        "--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", f"--use-file-for-fake-audio-capture={mic_file}"])

    # --- Rediseño: chat limpio, historial emergente y Ajustes con pestañas -------------------------
    convs = [
        {"id": "c1", "title": "Plan de la semana", "created_at": "2026-12-17T10:00:00Z"},
        {"id": "c2", "title": "Ideas para el avatar", "created_at": "2026-12-16T10:00:00Z"},
    ]
    thread = {"c1": [
        {"id": "m1", "conversation_id": "c1", "ordinal": 1, "role": "user", "content": "¿Qué conviene priorizar esta semana?"},
        {"id": "m2", "conversation_id": "c1", "ordinal": 2, "role": "assistant",
         "content": "Te propongo tres cosas:\n\n1. Cerrar la **configuración del proveedor**.\n2. Probar el chat con tu clave real.\n3. Revisar el aspecto de la app.\n\n¿Empezamos por la primera?"},
        {"id": "m3", "conversation_id": "c1", "ordinal": 3, "role": "user", "content": "Sí, y después las skills."},
    ]}
    page = native_panel(browser, snapshot_of(1), conversations=convs, messages=thread, view=None)
    page.set_viewport_size({"width": 848, "height": 698})
    expect(page.get_by_test_id("panel:message-list")).to_be_visible()
    for hidden in ("Revisar un diff", "Dejá, yo me encargo", "Movimiento reducido", "Reducir animaciones"):
        expect(page.get_by_text(hidden)).to_have_count(0)
    for name in ("Nueva conversación", "Historial de conversaciones", "Ajustes", "Ocultar el panel"):
        button = page.get_by_role("button", name=name, exact=True)
        expect(button).to_have_count(1)
        assert button.get_attribute("title") == name, name
        assert button.inner_text().strip() == "", f"el botón {name} no debe llevar texto"
    expect(page.locator(".top")).to_have_count(1)
    assert page.locator(".top").bounding_box()["height"] <= 44
    page.wait_for_timeout(450)
    page.screenshot(path=shots / "chat.png")
    page.get_by_test_id("panel:history-toggle").click()
    expect(page.get_by_test_id("panel:conversation-list")).to_contain_text("Ideas para el avatar")
    page.screenshot(path=shots / "history.png")
    # Fijar un chat lo sube al principio del listado; desfijarlo lo devuelve a su lugar.
    rows = page.get_by_test_id("panel:conversation-list").locator("li")
    expect(rows.first).to_contain_text("Plan de la semana")
    rows.nth(1).get_by_test_id("panel:conversation-pin").click()
    expect(rows.first).to_contain_text("Ideas para el avatar")
    assert args_of(page, "set_conversation_pinned", 0) == {"conversationId": "c2", "pinned": True}
    page.screenshot(path=shots / "history-pinned.png")
    rows.first.get_by_test_id("panel:conversation-pin").click()
    expect(rows.first).to_contain_text("Plan de la semana")
    # Un título largo se corta: no empuja los botones de fijar y borrar fuera del historial (TK #81).
    long_titles = [{"id": f"c{n}", "title": title, "created_at": "2026-12-17T10:00:00Z"}
                   for n, title in enumerate(("Corto", "W" * 48, "x" * 200))]
    titles_page = native_panel(browser, snapshot_of(1), conversations=long_titles, view=None)
    for width in (848, 428):
        titles_page.set_viewport_size({"width": width, "height": 698})
        if not titles_page.get_by_test_id("panel:conversation-list").count():
            titles_page.get_by_test_id("panel:history-toggle").click()
        edge = titles_page.locator(".history-panel").bounding_box()
        for button in titles_page.get_by_test_id("panel:conversation-delete").all():
            box = button.bounding_box()
            assert box["x"] + box["width"] <= edge["x"] + edge["width"], (width, box, edge)
        titles_page.screenshot(path=shots / f"history-long-titles-{width}.png")
    titles_page.close()
    # El audio de una respuesta se puede reproducir las veces que se quiera.
    plays = page.get_by_test_id("panel:message-play")
    expect(plays).to_have_count(1)
    plays.first.click()
    plays.first.click()
    assert len([i for i in page.evaluate("invocations") if i["command"] == "voice_speak"]) >= 1
    page.screenshot(path=shots / "chat-play.png")
    page.keyboard.press("Escape")
    expect(page.get_by_test_id("panel:conversation-list")).to_have_count(0)
    page.get_by_test_id("panel:tab-settings").click()
    for tab in ("provider", "agents", "projects", "triggers", "skills", "mcp", "avatar", "review", "profiles"):
        page.get_by_test_id(f"settings-tab-{tab}").click()
        page.wait_for_timeout(120)
        page.screenshot(path=shots / f"settings-{tab}.png")
    page.get_by_test_id("panel:tab-settings").click()
    page.get_by_test_id("panel:activity").click()
    page.wait_for_timeout(600)
    page.screenshot(path=shots / "activity.png")
    page.get_by_test_id("panel:activity").click()
    page.close()
    if os.environ.get("SHOTS_ONLY"):
        print("capturas en", shots)
        sys.exit(0)

    # --- Historial: 1.000 chats, renombrado, búsqueda, copia exacta y exportación (TK #200) ------
    archive = [{"id": f"archive-{n}", "title": f"Chat {n}", "created_at": "2026-12-17T10:00:00Z"}
               for n in range(1000)]
    original = "**Reunión**\n\n```js\n  const answer = 42;\n```\n\n```mermaid\nflowchart TD\nA --> B\n```"
    archived_messages = {"archive-26": [
        {"id": f"archive-message-{n}", "conversation_id": "archive-26", "ordinal": n,
         "role": "assistant", "content": original if n == 1 else f"Mensaje {n}",
         "created_at": "2026-12-17T10:05:00Z"}
        for n in range(1, 151)
    ]}
    archive_page = native_panel(browser, snapshot_of(0), conversations=archive, messages=archived_messages, view=None)
    archive_page.evaluate("""Object.defineProperty(navigator, 'clipboard', {value: {
        writeText: async (text) => { window.testClipboard = text; }
    }})""")
    archive_page.get_by_test_id("panel:history-toggle").press("Enter")
    history = archive_page.get_by_test_id("panel:conversation-list")
    expect(history.locator("li")).to_have_count(25)
    archive_page.get_by_role("button", name="Página siguiente").press("Enter")
    expect(history.locator("li").first).to_contain_text("Chat 25")
    archive_page.get_by_role("button", name="Renombrar Chat 26", exact=True).press("Enter")
    name = archive_page.get_by_role("textbox", name="Nombre de la conversación")
    expect(name).to_be_focused()
    name.fill("  ")
    name.press("Enter")
    expect(archive_page.get_by_role("alert")).to_contain_text("Escribí un nombre")
    assert count(archive_page, "rename_conversation") == 0
    name.fill("Notas de enero")
    name.press("Enter")
    expect(history).to_contain_text("Notas de enero")
    archive_page.get_by_role("button", name="Exportar Notas de enero a Markdown").press("Enter")
    expect(archive_page.get_by_text("Conversación exportada.")).to_be_visible()
    export = args_of(archive_page, "save_conversation_markdown")["markdown"]
    assert original in export and "Mensaje 150" in export
    search = archive_page.get_by_role("searchbox", name="Buscar en título y mensajes")
    search.fill("reunion")
    search.press("Enter")
    results = archive_page.get_by_test_id("panel:search-results")
    results.get_by_role("button", name="Notas de enero Coincidencia en el mensaje 1").press("Enter")
    match = archive_page.locator("#chat-message-archive-message-1")
    expect(match).to_be_focused()
    expect(archive_page.get_by_test_id("panel:message-list").locator(":scope > li")).to_have_count(30)
    match.get_by_role("button", name="Copiar bloque de código").first.press("Enter")
    expect(match.get_by_text("Copiado", exact=True)).to_be_visible()
    assert archive_page.evaluate("window.testClipboard") == "  const answer = 42;"
    match.get_by_role("button", name="Copiar mensaje 1", exact=True).press("Enter")
    archive_page.wait_for_function("(text) => window.testClipboard === text", arg=original)
    archive_page.get_by_test_id("panel:history-toggle").press("Enter")
    archive_page.get_by_role("button", name="Página siguiente").press("Enter")
    history.locator("li", has_text="Notas de enero").get_by_test_id("panel:conversation-delete").press("Enter")
    archive_page.get_by_test_id("confirm-yes").press("Enter")
    expect(history).not_to_contain_text("Notas de enero")
    search.fill("reunion")
    search.press("Enter")
    expect(archive_page.get_by_text("No se encontraron coincidencias.")).to_be_visible()
    archive_page.evaluate("window.backend.language = 'en'; window.mockEvent('language_changed', null)")
    expect(archive_page.get_by_role("searchbox", name="Search titles and messages")).to_be_focused()
    expect(archive_page.get_by_text("No matches found.")).to_be_visible()
    archive_page.get_by_role("searchbox").fill("")
    archive_page.get_by_role("searchbox").press("Enter")
    expect(archive_page.get_by_role("button", name="Rename Chat 0")).to_be_visible()
    archive_page.close()

    # --- Pausas de workflows: tarjeta en el panel y pose del avatar ---------------------------------
    page = native_panel(browser, snapshot_of(1), conversations=convs, messages=thread, view=None)
    expect(page.get_by_test_id("panel:pauses")).to_have_count(0)
    page.evaluate("""() => {
      backend.pauses = [{workflow_id: 'w', workflow_name: 'Envío semanal', step: {run_id: 'r9', seq: 1, path: 'p', node_id: 'p',
        node_type: 'human.approve', attempt: 1, state: 'waiting', input: {title: '¿Envío el resumen?'}, output: null, error: null,
        ports: [], started_at: 1, duration_ms: 0, tokens: 0, untrusted: false, note: null, idempotency_key: 'k'}}];
      mockEvent('workflow_changed', null);
    }""")
    card = page.get_by_test_id("panel:pauses")
    expect(card).to_contain_text("Envío semanal")
    expect(card).to_contain_text("¿Envío el resumen?")
    page.screenshot(path=shots / "pauses.png")
    card.get_by_test_id("wf:human-accept").click()
    expect(card).to_have_count(0)
    assert args_of(page, "workflow_answer") == {"runId": "r9", "path": "p", "accept": True, "value": None}
    page.close()

    context = browser.new_context(viewport={"width": 256, "height": 256})
    mock_host(context, AVATAR_MOCK, "avatar")
    waiting = context.new_page()
    waiting.on("pageerror", lambda error: page_errors.append(str(error)))
    waiting.goto(f"{origin}/avatar.html", wait_until="networkidle")
    expect(waiting.locator('svg[data-pose="approval"]')).to_have_count(1)
    waiting.wait_for_timeout(500)
    waiting.screenshot(path=shots / "avatar-approval.png")
    # Prioridad: el micrófono abierto gana a la pausa y, al cerrarse, la pausa vuelve.
    listening = "(v) => dispatchEvent(new StorageEvent('storage', {key: 'boetos:listening', newValue: v}))"
    waiting.evaluate(listening, "true")
    expect(waiting.locator('svg[data-pose="listening"]')).to_have_count(1)
    waiting.evaluate(listening, "false")
    expect(waiting.locator('svg[data-pose="approval"]')).to_have_count(1)
    waiting.evaluate("mockEvent('workflow_waiting', false)")
    expect(waiting.locator('svg[data-pose="approval"]')).to_have_count(0)
    context.close()

    # --- Demo en navegador: panel y avatar compartidos por localStorage ---------------------------
    context = browser.new_context(viewport={"width": 848, "height": 698})
    panel = context.new_page()
    panel.on("pageerror", lambda error: page_errors.append(str(error)))
    avatar = context.new_page()
    avatar.on("pageerror", lambda error: page_errors.append(str(error)))
    panel.goto(f"{origin}/panel.html", wait_until="networkidle")
    avatar.set_viewport_size({"width": 256, "height": 256})
    avatar.goto(f"{origin}/avatar.html", wait_until="networkidle")
    expect(avatar.locator("svg")).to_have_attribute("data-pose", "ready")
    # La vista previa del avatar y el movimiento reducido viven en Ajustes > Avatar.
    settings_tab(panel, "avatar")
    panel.get_by_label("Vista previa del avatar").select_option(label="Completado con avisos")
    expect(avatar.locator("svg")).to_have_attribute("data-pose", "success_soft")
    panel.get_by_label("Vista previa del avatar").select_option(label="Error")
    expect(avatar.locator("svg")).to_have_attribute("data-pose", "error")
    panel.get_by_label("Reducir animaciones").check()
    expect(avatar.locator("svg")).to_have_attribute("data-motion", "false")
    panel.get_by_label("Reducir animaciones").uncheck()
    chat_view(panel)

    # UX-01: abrir con el atajo (demo: visibilidad false→true) deja el campo de mensaje enfocado.
    avatar.evaluate("localStorage.setItem('boetos:demo-visibility', 'false')")
    panel.wait_for_timeout(150)
    avatar.evaluate("localStorage.setItem('boetos:demo-visibility', 'true')")
    expect(panel.locator("#chat-input")).to_be_focused()

    # Vista de privacidad: destino remoto exacto, omisiones con motivo y credencial faltante.
    settings_tab(panel, "review")
    panel.get_by_role("button", name="Usar un diff de ejemplo").click()
    panel.get_by_role("button", name="Preparar revisión").click()
    privacy = panel.locator(".privacy")
    expect(privacy).to_contain_text("Internet: el diff se enviará a https://api.example.test/v1/chat/completions")
    expect(privacy).to_contain_text("package-lock.json")
    expect(privacy).to_contain_text("archivo de dependencias")
    expect(privacy).to_contain_text("src/config.ts")
    expect(privacy).to_contain_text("Falta la clave del proveedor.")
    expect(panel.get_by_role("button", name="Enviar", exact=True)).to_be_disabled()
    panel.get_by_role("button", name="Cancelar", exact=True).click()
    expect(panel.locator(".privacy")).to_have_count(0)
    expect(panel.locator("#patch")).to_have_value(re.compile("diff --git"))
    # El diff a medio pegar sobrevive a una ida y vuelta por el chat.
    chat_view(panel)
    settings_tab(panel, "review")
    expect(panel.locator("#patch")).to_have_value(re.compile("diff --git"))

    # Credencial: el campo queda vacío tras guardar y la clave nunca aparece en la página.
    expect(panel.get_by_text("almacén de credenciales de tu sistema operativo")).to_be_visible()
    expect(panel.get_by_text("No hay una clave guardada.")).to_be_visible()
    expect(panel.locator("#secret")).to_have_attribute("type", "password")
    panel.locator("#secret").fill(SECRET)
    panel.get_by_role("button", name="Guardar clave").click()
    expect(panel.get_by_text("Clave guardada.", exact=True)).to_be_visible()
    expect(panel.get_by_text("Hay una clave guardada.")).to_be_visible()
    expect(panel.locator("#secret")).to_have_value("")
    assert SECRET not in panel.evaluate("document.documentElement.outerHTML + document.body.innerText")
    assert SECRET not in panel.evaluate("JSON.stringify(Object.entries(localStorage))")
    panel.screenshot(path=shots / "settings.png", full_page=True)

    # Revisión completa: borrador como texto plano, luego resultado con referencias internas.
    panel.get_by_role("button", name="Preparar revisión").click()
    expect(panel.locator(".privacy")).to_contain_text("Clave guardada en el almacén del sistema.")
    panel.get_by_role("button", name="Enviar", exact=True).click()
    expect(panel.get_by_text("Borrador ·")).to_be_visible(timeout=6_000)
    expect(panel.locator(".draft-text")).to_contain_text("La lectura de configuración", timeout=6_000)
    expect(panel.get_by_text("Resultado", exact=True)).to_be_visible(timeout=12_000)
    expect(panel.locator(".review-result")).to_contain_text("La revisión cubre 2 archivo(s)")
    expect(panel.locator(".draft-text")).to_have_count(0)
    expect(avatar.locator("svg")).to_have_attribute("data-pose", "success")
    before_url = panel.url
    panel.get_by_role("link", name="Ver F1:H1").first.click()
    expect(panel.locator(".ref-detail")).to_contain_text("src/config.ts · líneas 1–3")
    assert panel.url == before_url, panel.url
    panel.get_by_text("Omitido (1)").click()
    expect(panel.locator(".review-result")).to_contain_text("package-lock.json · archivo de dependencias")
    panel.get_by_text("Verificación", exact=True).click()
    expect(panel.locator(".review-result")).to_contain_text("sin avisos")
    panel.screenshot(path=shots / "panel.png", full_page=True)

    # Cancelación durante la ejecución y «Repetir revisión» (prepara un plan nuevo).
    panel.get_by_role("button", name="Nueva tarea").click()
    panel.locator("#objective").fill("Algo largo")
    panel.get_by_role("button", name="Preparar revisión").click()
    panel.get_by_role("button", name="Enviar", exact=True).click()
    panel.get_by_role("button", name="Detener").click()
    expect(panel.get_by_text("Se detuvo la tarea. No hay resultado.")).to_be_visible(timeout=5_000)
    panel.get_by_role("button", name="Repetir revisión").click()
    expect(panel.locator(".privacy")).to_be_visible()
    panel.get_by_role("button", name="Cancelar", exact=True).click()

    # Falla del proveedor: error clasificado con su acción.
    panel.locator("#objective").fill("Esto falla")
    panel.get_by_role("button", name="Preparar revisión").click()
    panel.get_by_role("button", name="Enviar", exact=True).click()
    expect(panel.get_by_text("El proveedor no está disponible. Reintentá más tarde.")).to_be_visible(timeout=12_000)
    expect(panel.get_by_role("button", name="Repetir revisión")).to_be_enabled()

    # Resultado hostil: HTML del modelo se pinta como texto, sin elementos activos.
    panel.get_by_role("button", name="Nueva tarea").click()
    panel.locator("#objective").fill("html")
    panel.get_by_role("button", name="Preparar revisión").click()
    panel.get_by_role("button", name="Enviar", exact=True).click()
    expect(panel.locator(".review-result")).to_be_visible(timeout=12_000)
    assert panel.evaluate("window.pwned") is None
    expect(panel.locator(".review-result img, .review-result script, .review-result b")).to_have_count(0)
    expect(panel.locator(".review-result")).to_contain_text("<img src=x")
    expect(panel.locator(".review-result")).to_contain_text("<b>Cambios</b> en src/config.ts")
    expect(panel.locator(".history li")).to_have_count(4)

    # Conversaciones: crear, escribir, y ver al asistente cuando termina la revisión adherida.
    chat_view(panel)
    panel.get_by_test_id("panel:new-conversation").click()
    panel.locator("#chat-input").fill("Mirá este cambio")
    panel.get_by_role("button", name="Enviar", exact=True).click()
    expect(panel.locator(".messages li[data-role='user']")).to_contain_text("Mirá este cambio")
    # Reabrir con una conversación elegida enfoca el campo de mensaje.
    avatar.evaluate("localStorage.setItem('boetos:demo-visibility', 'false')")
    panel.wait_for_timeout(150)
    avatar.evaluate("localStorage.setItem('boetos:demo-visibility', 'true')")
    expect(panel.locator("#chat-input")).to_be_focused()
    settings_tab(panel, "review")
    panel.get_by_role("button", name="Nueva tarea").click()
    panel.get_by_role("button", name="Preparar revisión").click()
    panel.locator(".privacy").get_by_role("button", name="Enviar", exact=True).click()
    expect(panel.get_by_text("Resultado", exact=True)).to_be_visible(timeout=12_000)
    chat_view(panel)
    expect(panel.locator(".messages li[data-role='assistant']")).to_contain_text("La revisión cubre", timeout=12_000)

    # Historial: se abre con su icono, lista la conversación y se cierra con Escape.
    panel.get_by_test_id("panel:history-toggle").click()
    expect(panel.get_by_test_id("panel:conversation-list")).to_contain_text("Mirá este cambio")
    panel.keyboard.press("Escape")
    expect(panel.get_by_test_id("panel:conversation-list")).to_have_count(0)
    # Borrar con confirmación: la conversación desaparece y las tareas quedan en el historial.
    panel.get_by_test_id("panel:history-toggle").click()
    panel.get_by_test_id("panel:conversation-delete").click()
    panel.get_by_test_id("confirm-yes").click()
    expect(panel.get_by_text("Todavía no hay conversaciones.")).to_be_visible()
    expect(panel.locator(".messages")).to_have_count(0)
    panel.keyboard.press("Escape")
    settings_tab(panel, "review")
    assert panel.locator(".history li").count() >= 5
    chat_view(panel)

    # Avatar escalado a dimensiones representativas (64-256 CSS): proporción y poses completas.
    def arms_inside(page):
        return page.evaluate(
            """() => {
              const box = document.querySelector('.surface').getBoundingClientRect();
              const slack = 1.5;
              return [...document.querySelectorAll('.left-arm, .right-arm, .head, .feet')].every((part) => {
                const r = part.getBoundingClientRect();
                return r.left >= box.left - slack && r.top >= box.top - slack &&
                  r.right <= box.right + slack && r.bottom <= box.bottom + slack;
              });
            }"""
        )

    settings_tab(panel, "avatar")
    for size in (64, 128, 192, 256):
        avatar.set_viewport_size({"width": size, "height": size})
        expect(avatar.locator("svg")).to_have_attribute("data-pose", "ready")
        assert abs(avatar.evaluate("document.querySelector('svg').getBoundingClientRect().width") - size) < 0.5
        for label in ("Completado", "Verificando las referencias", "Enviando al proveedor", "Error", "Listo"):
            panel.get_by_label("Vista previa del avatar").select_option(label=label)
            panel.wait_for_timeout(120)
            assert arms_inside(avatar), (size, label)
        panel.get_by_label("Vista previa del avatar").select_option(label="Completado")
        avatar.screenshot(path=shots / f"avatar-{size}.png")

    # Galería (misma pestaña Avatar).
    for choice in panel.get_by_label("Animación").locator("option").all():
        panel.get_by_label("Animación").select_option(choice.get_attribute("value"))
        expect(panel.locator(".exhibit-robot svg")).to_have_attribute("data-pose", choice.get_attribute("value"))
    panel.get_by_label("Animación").select_option("listening")
    expect(panel.get_by_text("Micrófono abierto (dictado o escucha activa)", exact=True)).to_be_visible()
    panel.get_by_label("Animación").select_option("analyzing")
    panel.get_by_label("Fondo").select_option("light")
    panel.get_by_label("Escala").select_option("2")
    panel.get_by_role("button", name="Pausar").click()
    expect(panel.locator(".exhibit-robot svg")).to_have_attribute("data-motion", "false")
    panel.screenshot(path=shots / "gallery.png", full_page=True)

    # --- Máscara nativa del avatar: coordenadas lógicas y proporciones en 64/128/256 -------------
    context = browser.new_context(viewport={"width": 128, "height": 128})
    mock_host(context, AVATAR_MOCK, "avatar")
    # El efecto de aparecer empieza al cargar y dura un momento: se anota desde el principio, para
    # no perderlo con la máquina cargada.
    context.add_init_script("""
      window.fxSeen = [];
      new MutationObserver(() => {
        const fx = document.querySelector('[data-testid="avatar-fx"]')?.dataset.fx;
        if (fx) window.fxSeen.push(fx);
      }).observe(document, {subtree: true, childList: true, attributes: true, attributeFilter: ['data-fx']});
    """)
    avatar_native = context.new_page()
    avatar_native.on("pageerror", lambda error: page_errors.append(str(error)))
    avatar_native.goto(f"{origin}/avatar.html", wait_until="networkidle")
    expect(avatar_native).to_have_title("Avatar de Boetos")
    avatar_native.evaluate("window.mockLanguage = 'en'; mockEvent('language_changed', null)")
    expect(avatar_native).to_have_title("Boetos avatar")
    avatar_native.wait_for_function("hitMasks.length > 0")
    masks = {}
    for size in (64, 128, 192, 256):
        avatar_native.evaluate("hitMasks.length = 0")
        avatar_native.set_viewport_size({"width": size, "height": size})
        avatar_native.wait_for_function("hitMasks.length > 0")
        mask = avatar_native.evaluate("hitMasks[hitMasks.length - 1]")
        assert len(mask) == 5, mask
        for region in mask:
            assert region["x"] >= -1 and region["y"] >= -1, (size, region)
            assert region["x"] + region["width"] <= size + 1, (size, region)
            assert region["y"] + region["height"] <= size + 1, (size, region)
        masks[size] = mask
    # Sonidos: al cambiar de animación suena algo; con el interruptor apagado, nada.
    avatar_native.evaluate("mockEvent('window_visibility', {visible: true})")
    # Efecto de aparecer: anillo y destellos un momento, y después nada.
    avatar_native.wait_for_function("fxSeen.includes('appear')")
    # Se congela la animación a mitad de camino para poder verla en la captura.
    avatar_native.evaluate("document.getAnimations().forEach((a) => { a.pause(); a.currentTime = 330; })")
    avatar_native.screenshot(path=shots / "avatar-appear.png")
    avatar_native.evaluate("document.getAnimations().forEach((a) => a.play())")
    expect(avatar_native.get_by_test_id("avatar-fx")).to_have_count(0, timeout=4000)
    avatar_native.evaluate("""(() => {
      window.__osc = 0;
      window.__hz = [];
      const node = () => ({connect() { return node(); }});
      window.AudioContext = class {
        constructor() { this.state = 'running'; this.currentTime = 0; this.destination = {}; }
        createOscillator() {
          window.__osc++;
          const frequency = {set value(hz) { window.__hz.push(hz); }};
          return {frequency, connect() { return node(); }, start() {}, stop() {}};
        }
        createGain() { return {gain: {setValueAtTime() {}, exponentialRampToValueAtTime() {}}, connect() { return node(); }}; }
        async resume() {}
      };
    })()""")
    # Micrófono abierto: aparece la insignia roja y se ve a simple vista; al cerrarlo, desaparece.
    avatar_native.set_viewport_size({"width": 256, "height": 256})
    avatar_native.evaluate("window.dispatchEvent(new StorageEvent('storage', {key: 'boetos:listening', newValue: 'true'}))")
    expect(avatar_native.get_by_test_id("avatar-mic")).to_be_visible()
    avatar_native.screenshot(path=shots / "avatar-mic.png")
    # La insignia recibe clics (tiene su zona en la máscara nativa) y pide apagar el micrófono (TK #80).
    for size in (64, 256):
        avatar_native.evaluate("hitMasks.length = 0")
        avatar_native.set_viewport_size({"width": size, "height": size})
        avatar_native.wait_for_function("hitMasks.length > 0")
        mask = avatar_native.evaluate("hitMasks[hitMasks.length - 1]")
        badge = avatar_native.get_by_test_id("avatar-mic").bounding_box()
        assert len(mask) == 6 and badge["width"] >= 16, (mask, badge)
        assert mask[5]["x"] < badge["x"] and mask[5]["x"] + mask[5]["width"] > badge["x"] + badge["width"], (mask[5], badge)
        avatar_native.evaluate("localStorage.removeItem('boetos:stop-listening')")
        avatar_native.get_by_test_id("avatar-mic").click()
        assert avatar_native.evaluate("localStorage.getItem('boetos:stop-listening')"), "el clic debe pedir apagar el micrófono"
    avatar_native.evaluate("window.dispatchEvent(new StorageEvent('storage', {key: 'boetos:listening', newValue: 'false'}))")
    expect(avatar_native.get_by_test_id("avatar-mic")).to_have_count(0)
    avatar_native.evaluate("window.dispatchEvent(new StorageEvent('storage', {key: 'boetos:listening', newValue: 'true'}))")
    avatar_native.wait_for_function("window.__osc > 0")
    # Ninguna nota baja de un tono audible, con el pitch que tenga el tema.
    assert min(avatar_native.evaluate("window.__hz")) >= 180, "sonido demasiado grave para oírse"
    avatar_native.evaluate("window.dispatchEvent(new StorageEvent('storage', {key: 'boetos:listening', newValue: 'false'}))")
    avatar_native.evaluate("localStorage.setItem('boetos.sfx', JSON.stringify({on: false, volume: 0.5})); window.__osc = 0")
    avatar_native.wait_for_timeout(500)
    avatar_native.evaluate("window.dispatchEvent(new StorageEvent('storage', {key: 'boetos:listening', newValue: 'true'}))")
    avatar_native.wait_for_timeout(300)
    assert avatar_native.evaluate("window.__osc") == 0, "con los sonidos apagados no debe sonar nada"
    avatar_native.evaluate("localStorage.removeItem('boetos.sfx')")
    avatar_native.evaluate("window.dispatchEvent(new StorageEvent('storage', {key: 'boetos:listening', newValue: 'false'}))")
    expect(avatar_native.get_by_test_id("avatar-mic")).to_have_count(0)
    # Al cerrar la app el avatar se desvanece.
    avatar_native.evaluate("mockEvent('avatar_vanish', null)")
    avatar_native.wait_for_function("fxSeen.includes('vanish')")
    avatar_native.wait_for_timeout(350)
    avatar_native.screenshot(path=shots / "avatar-vanish.png")
    # Tema de la persona: otro dibujo, otra zona clicable y otro efecto de inicio, sin reiniciar.
    avatar_native.evaluate(f"window.mockTheme = {json.dumps(THEME_ORANGE)}; hitMasks.length = 0; mockEvent('theme_changed', null)")
    avatar_native.wait_for_function("hitMasks.length > 0")
    assert len(avatar_native.evaluate("hitMasks[hitMasks.length - 1]")) == 2
    expect(avatar_native.locator("#orange-body")).to_have_count(1)
    avatar_native.evaluate("mockEvent('window_visibility', {visible: false}); mockEvent('window_visibility', {visible: true})")
    expect(avatar_native.get_by_test_id("avatar-body")).to_have_attribute("data-kind", "burst")
    expect(avatar_native.locator(".fx .spark")).to_have_count(12)
    expect(avatar_native.locator(".fx .ring")).to_have_count(0)
    avatar_native.screenshot(path=shots / "avatar-theme-orange.png")
    # Un dibujo con geometría enorme y estilo en la raíz no pinta ni recibe clics fuera de su margen (#190).
    hostile = {**THEME_ORANGE, "id": "invasor", "svg": '<svg viewBox="0 0 200 200" class="pcard" style="position:fixed;inset:-500px">'
               '<g class="body-rig"><rect id="invasor" x="-5000" y="-5000" width="10000" height="10000" fill="#f00"/></g></svg>'}
    avatar_native.set_viewport_size({"width": 900, "height": 900})
    avatar_native.evaluate(f"window.mockTheme = {json.dumps(hostile)}; mockEvent('theme_changed', null)")
    expect(avatar_native.locator("#invasor")).to_have_count(1)
    painted = avatar_native.evaluate("""() => {
      const host = document.querySelector('.theme-character');
      // Con tamaño fijo y lejos de los bordes, para tener puntos alrededor que mirar.
      Object.assign(host.style, {position: 'fixed', left: '300px', top: '300px', width: '200px', height: '200px'});
      document.head.insertAdjacentHTML('beforeend', '<style id="hit-all">* { pointer-events: auto !important; }</style>');
      const r = host.getBoundingClientRect();
      const root = host.querySelector('svg'), at = (x, y) => document.elementsFromPoint(x, y).some(e => host.contains(e));
      // Puntos a 30 % del lado hacia afuera de cada borde, dentro de la ventana.
      const out = [[r.left - r.width * .3, r.top + r.height / 2], [r.right + r.width * .3, r.top + r.height / 2],
        [r.left + r.width / 2, r.top - r.height * .3], [r.left + r.width / 2, r.bottom + r.height * .3]]
        .filter(([x, y]) => x > 0 && y > 0 && x < innerWidth && y < innerHeight);
      return {inside: at(r.left + r.width / 2, r.top + r.height / 2), points: out.length,
        outside: out.filter(([x, y]) => at(x, y)).length, attrs: [root.getAttribute('style'), root.getAttribute('class')]};
    }""")
    assert painted["inside"] and painted["points"] > 0 and painted["outside"] == 0, painted
    assert painted["attrs"] == [None, None], painted
    avatar_native.evaluate("document.getElementById('hit-all').remove(); document.querySelector('.theme-character').removeAttribute('style')")
    # Personajes integrados con dibujo propio: cada uno se renderiza con la tubería real (ThemeCharacter),
    # muestra una expresión por pose, conserva su zona clicable y se ve en reposo, éxito, error y pensando.
    optional = ["bar", "hover", "active", "raised", "raised_hover", "outline", "field"]
    for theme_dir in sorted((ROOT / "src-tauri" / "themes").iterdir()):
        svg_file = theme_dir / "character.svg"
        if not svg_file.exists():
            continue
        manifest = json.loads((theme_dir / "theme.json").read_text(encoding="utf-8"))
        view = {
            "id": theme_dir.name, "builtin": True, "name": manifest["name"], "greeting": manifest["greeting"],
            "palette": {**{k: None for k in optional}, **manifest["palette"]},
            "appear": manifest["vfx"]["appear"], "vanish": manifest["vfx"]["vanish"],
            "pitch": manifest["sound"]["pitch"], "wave": manifest["sound"]["wave"],
            "silhouette": manifest["silhouette"], "svg": svg_file.read_text(encoding="utf-8"),
        }
        avatar_native.evaluate(
            f"window.mockTheme = {json.dumps(view)}; hitMasks.length = 0; mockEvent('theme_changed', null)")
        avatar_native.wait_for_function("hitMasks.length > 0")
        assert len(avatar_native.evaluate("hitMasks[hitMasks.length - 1]")) == len(manifest["silhouette"]), theme_dir.name
        expect(avatar_native.locator(".theme-character .body-rig")).to_have_count(1)
        assert avatar_native.evaluate("getComputedStyle(document.documentElement).getPropertyValue('--aqua').trim()") == manifest["palette"]["accent"]
        # El efecto de inicio del tema: su tipo llega al avatar y, si es glitch, se ven las barras de interferencia.
        avatar_native.evaluate("mockEvent('window_visibility', {visible: false}); mockEvent('window_visibility', {visible: true})")
        expect(avatar_native.get_by_test_id("avatar-body")).to_have_attribute("data-kind", manifest["vfx"]["appear"]["kind"])
        if manifest["vfx"]["appear"]["kind"] == "glitch":
            assert "glitch-bar" in avatar_native.evaluate("getComputedStyle(document.querySelector('.fx'), '::before').animationName")
        # Captura congelada a mitad del efecto, para revisarlo a simple vista.
        avatar_native.evaluate("document.getAnimations().forEach((a) => { a.pause(); a.currentTime = 330; })")
        avatar_native.screenshot(path=shots / f"avatar-fx-{theme_dir.name}.png")
        avatar_native.evaluate("document.getAnimations().forEach((a) => a.play())")
        avatar_native.wait_for_timeout(1300)
        for name, state in (("ready", "idle"), ("success", "completed"), ("error", "failed"), ("thinking", "queued")):
            avatar_native.evaluate(f"mockEvent('demo_activity', {{state: '{state}', stage: null}})")
            avatar_native.wait_for_timeout(450)
            # Exactamente una expresión de ojos visible a la vez, y el dibujo ocupa su espacio.
            shown = avatar_native.evaluate(
                "new Set([...document.querySelectorAll('.theme-character [data-eyes]')]"
                ".filter((e) => e.style.display !== 'none' && e.closest('.eyes')).map((e) => e.dataset.eyes)).size")
            assert shown == 1, (theme_dir.name, name, shown)
            box = avatar_native.locator(".theme-character svg").bounding_box()
            assert box and box["width"] > 100 and box["height"] > 100, (theme_dir.name, name, box)
            avatar_native.screenshot(path=shots / f"avatar-theme-{theme_dir.name}-{name}.png")
        avatar_native.evaluate("mockEvent('demo_activity', {state: 'idle', stage: null})")
    # Los puntos extremos del dibujo (unidades del viewBox 200) caen dentro de alguna elipse:
    # sin estos, `SetWindowRgn` recortaría antenas, orejas, manos o pies en la ventana real.
    extremities = [
        (54, 16), (144, 16),  # puntas de antenas (con salto: y≈8)
        (30, 80), (170, 80),  # bordes de orejas
        (38, 156), (162, 156),  # manos abajo, borde inferior
        (60, 173), (140, 173),  # pies, esquinas
    ]
    for size in (64, 128, 256):
        for ux, uy in extremities:
            px, py = ux * size / 200, uy * size / 200
            inside = any(
                ((px - (r["x"] + r["width"] / 2)) / (r["width"] / 2)) ** 2 +
                ((py - (r["y"] + r["height"] / 2)) / (r["height"] / 2)) ** 2 <= 1.02
                for r in masks[size]
            )
            assert inside, (size, ux, uy, masks[size])
    # Misma silueta a distinta escala: el ancho relativo al viewport se mantiene.
    head = 2  # la tercera región (cabeza) es la más ancha
    assert abs(masks[64][head]["width"] / 64 - masks[128][head]["width"] / 128) < 0.01
    assert abs(masks[128][head]["width"] / 128 - masks[192][head]["width"] / 192) < 0.01
    assert abs(masks[192][head]["width"] / 192 - masks[256][head]["width"] / 256) < 0.01
    avatar_native.close()

    # --- Panel nativo con IPC simulado ------------------------------------------------------------
    # 1. Eventos anteriores y posteriores al cursor: los oyentes se registran antes del snapshot,
    #    el evento viejo (seq 4) se descarta y el nuevo (seq 6) se aplica tras el snapshot.
    page = native_panel(
        browser,
        snapshot_of(5, task("t1", "Resumí", attempt("a1", 1, "running", "sending"))),
        hold=True,
    )
    page.wait_for_function("invocations.some((i) => i.command === 'get_activity')")
    assert page.evaluate("invocations.findIndex((i) => i.command === 'plugin:event|listen') < invocations.findIndex((i) => i.command === 'get_activity')")
    page.evaluate("mockEvent('task_activity', ev(4, 't1', 'a1', 'completed'))")
    page.evaluate("mockEvent('task_activity', ev(6, 't1', 'a1', 'running', 'streaming', 'stage_changed'))")
    page.evaluate("backend.release()")
    expect(page.get_by_text("Borrador · Escribiendo el borrador")).to_be_visible()
    expect(page.get_by_text("Resultado", exact=True)).to_have_count(0)
    # Evento ya aplicado (seq <= cursor) tras cargar: se ignora.
    page.evaluate("mockEvent('task_activity', ev(6, 't1', 'a1', 'completed'))")
    expect(page.get_by_text("Borrador · Escribiendo el borrador")).to_be_visible()

    # Borrador: como máximo una mutación de DOM por frame aunque lleguen muchos fragmentos juntos.
    mutations = page.evaluate(
        """async () => {
          const target = document.querySelector('.draft-text');
          let records = 0;
          const observer = new MutationObserver((list) => { records += list.length; });
          observer.observe(target, {childList: true, characterData: true, subtree: true});
          for (let i = 0; i < 60; i++) sendChunk('a1', 'x' + i + ' ');
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
          observer.disconnect();
          return records;
        }"""
    )
    assert 1 <= mutations <= 2, mutations
    expect(page.locator(".draft-text")).to_contain_text("x59")

    # El borrador de un intento terminal nunca se muestra como resultado.
    page.evaluate(
        "backend.tasks.t1 = task('t1', 'Resumí', [attempt('a1', 1, 'completed', null, {result: result('Resultado **final**')})]);"
        "mockEvent('task_activity', ev(7, 't1', 'a1', 'completed'))"
    )
    expect(page.get_by_text("Resultado", exact=True)).to_be_visible()
    expect(page.locator(".markdown strong")).to_have_text("final")
    expect(page.get_by_text("x59")).to_have_count(0)
    page.evaluate("sendChunk('a1', 'tardío ')")
    page.wait_for_timeout(120)
    expect(page.get_by_text("tardío")).to_have_count(0)
    expect(page.get_by_text("Borrador")).to_have_count(0)

    # Un intento fallido con borrador tampoco lo muestra.
    page.evaluate(
        "backend.tasks.t2 = task('t2', 'Otro', [attempt('b1', 1, 'failed', null, {error_code: 'provider_timeout'})]);"
        "mockEvent('task_activity', ev(8, 't2', 'b1', 'queued'));"
    )
    expect(page.get_by_text("Otro", exact=True).first).to_be_visible()
    page.evaluate("sendChunk('b1', 'parcial-fallido', 't2')")
    page.evaluate("mockEvent('task_activity', ev(9, 't2', 'b1', 'failed'))")
    expect(page.get_by_text("El proveedor tardó demasiado en responder.")).to_be_visible()
    page.wait_for_timeout(120)
    expect(page.get_by_text("parcial-fallido")).to_have_count(0)
    expect(page.get_by_role("button", name="Repetir revisión")).to_be_enabled()
    page.close()

    # 2. Resync explícito y por salto de secuencia; resultado como texto seguro (sin HTML activo).
    hostile = 'Hecho <img src=x onerror="window.pwned=1"> [enlace](javascript:alert(1)) <script>window.pwned=2</script>'
    page = native_panel(browser, snapshot_of(9, task("t1", "Resumí", attempt("a1", 1, "running", "sending"))))
    expect(page.get_by_text("Borrador ·")).to_be_visible()
    before = count(page, "get_activity")
    page.evaluate(
        f"backend.snapshot = {json.dumps(snapshot_of(12, task('t1', 'Resumí', attempt('a1', 1, 'completed', None, result=result(hostile)))))};"
        "mockEvent('task_activity_resync', null)"
    )
    expect(page.get_by_text("Resultado", exact=True)).to_be_visible()
    assert count(page, "get_activity") == before + 1
    assert page.evaluate("window.pwned") is None
    expect(page.locator(".markdown img, .markdown script, .markdown a")).to_have_count(0)
    expect(page.locator(".markdown")).to_contain_text("<img src=x")
    page.evaluate(
        f"backend.snapshot = {json.dumps(snapshot_of(30, task('t1', 'Resumí', attempt('a1', 1, 'completed', None, result=result('Tras el salto')))))};"
        "mockEvent('task_activity', ev(25, 't1', 'a1', 'completed'))"
    )
    expect(page.get_by_text("Tras el salto")).to_be_visible()
    assert count(page, "get_activity") == before + 2
    page.close()

    # 3. Revisión: privacidad nativa, `task_input` intacto, descarte, cancelación y repetición.
    page = native_panel(
        browser, snapshot_of(0),
        plans=[plan("p1", omissions=[LOCK]), plan("p2"), plan("p3", kind="remote", endpoint="https://api.example.test/v1")],
    )
    expect(page.get_by_role("button", name="Preparar revisión")).to_be_disabled()
    page.locator("#patch").fill("diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n")
    page.get_by_role("button", name="Preparar revisión").click()
    assert args_of(page, "prepare_review")["objective"] is None
    privacy = page.locator(".privacy")
    expect(privacy).to_contain_text("Servidor local: http://127.0.0.1:11434/v1/chat/completions")
    expect(privacy).to_contain_text("Cargo.lock")
    expect(privacy).to_contain_text("archivo de dependencias")
    expect(privacy).to_contain_text("Omitido (no se envía): 1")
    expect(privacy).to_contain_text("recortado")
    expect(privacy).to_contain_text("≈ 120 tokens estimados de 32000 de contexto")
    # Cancelar descarta el plan en el host.
    page.get_by_role("button", name="Cancelar", exact=True).click()
    assert args_of(page, "discard_review_plan") == {"planId": "p1"}
    expect(page.locator(".privacy")).to_have_count(0)
    # Enviar pasa `task_input` sin modificar.
    page.get_by_role("button", name="Preparar revisión").click()
    expect(page.locator(".privacy")).to_be_visible()
    page.evaluate("backend.started = {task_id: 't9', attempt_id: 'a9'}")
    page.get_by_role("button", name="Enviar", exact=True).click()
    start = args_of(page, "start_task")
    assert start["input"] == plan("p2")["task_input"], start
    assert isinstance(start["requestId"], str) and start["requestId"]
    page.evaluate(
        "backend.tasks.t9 = task('t9', 'Revisar el diff', [attempt('a9', 1, 'queued')]);"
        "mockEvent('task_activity', ev(1, 't9', 'a9', 'queued'))"
    )
    expect(page.locator(".submitted")).to_contain_text("Revisar el diff")
    page.evaluate("mockEvent('task_activity', ev(2, 't9', 'a9', 'running', 'sending', 'stage_changed'))")
    expect(page.get_by_text("Borrador · Enviando al proveedor")).to_be_visible()
    page.get_by_role("button", name="Detener").click()
    assert args_of(page, "cancel_task") == {"taskId": "t9"}
    page.evaluate("mockEvent('task_activity', ev(3, 't9', 'a9', 'cancelling'))")
    expect(page.get_by_role("button", name="Detener")).to_be_disabled()
    page.evaluate(
        "backend.tasks.t9 = task('t9', 'Revisar el diff', [attempt('a9', 1, 'cancelled')]);"
        "mockEvent('task_activity', ev(4, 't9', 'a9', 'cancelled'))"
    )
    expect(page.get_by_text("Se detuvo la tarea. No hay resultado.")).to_be_visible()
    # «Repetir revisión» vuelve a preparar (plan nuevo) y nunca usa retry_task.
    page.get_by_role("button", name="Repetir revisión").click()
    expect(page.locator(".privacy")).to_contain_text("Internet: el diff se enviará a https://api.example.test/v1")
    assert count(page, "prepare_review") == 3
    assert count(page, "retry_task") == 0
    page.close()

    # La planificación, el despacho y la consolidación son observables y cancelables.
    page = native_panel(browser, snapshot_of(1, task("td", "Revisar", attempt("ad", 1, "running", "planning"))))
    expect(page.locator(".draft-label")).to_contain_text("Planificando la tarea")
    for seq, stage, label in [(2, "delegating", "Delegando subtareas"), (3, "consolidating", "Consolidando resultados")]:
        page.evaluate("([seq, stage]) => mockEvent('task_activity', ev(seq, 'td', 'ad', 'running', stage, 'stage_changed'))",
                      [seq, stage])
        expect(page.locator(".draft-label")).to_contain_text(label)
        expect(page.get_by_test_id("panel:cancel-task")).to_be_enabled()
    page.close()

    # 4. Resultado de revisión con referencias internas y texto hostil; omisiones y verificación discretas.
    review = {
        "output_schema_version": 1, "summary": "Resumen",
        "result": {"language": "es", "summary": 'Resumen <img src=x onerror="window.pwned=3">',
                   "changes": [{"title": "<b>t</b>", "detail": "d", "refs": ["F1:H1"]}], "risks": [
                       {"detail": "Riesgo", "refs": ["F1:H1", "F9:H9"]}]},
        "references": [{"id": "F1:H1", "path": "src/a.rs", "old_path": "src/a.rs", "new_path": "src/a.rs",
                        "old_lines": {"start": 3, "end": 5}, "new_lines": {"start": 3, "end": 9}, "truncated": False}],
        "validation": {"repair_used": True, "groups": [{"warnings": [{"kind": "discarded_reference", "field": "risks[0]", "id": "F9:H9"}]}],
                       "subtasks": [{"summary": "Actualiza la validación de entrada.", "allowed_refs": ["F1:H1"],
                                     "cited_refs": ["F1:H1", "F1:H1"]},
                                    {"summary": "Revisa la salida <script>.", "allowed_refs": ["F2:H1"],
                                     "cited_refs": ["F1:H1", "F2:H1"]}]},
        "omissions": [LOCK],
    }
    page = native_panel(browser, snapshot_of(3, task("t1", "Revisar", attempt("a1", 1, "completed", None, result=review))))
    expect(page.locator(".review-result")).to_contain_text("Resumen <img src=x")
    expect(page.locator(".review-result img, .review-result b, .review-result script")).to_have_count(0)
    assert page.evaluate("window.pwned") is None
    url = page.url
    page.get_by_role("link", name="Ver F1:H1").first.click()
    expect(page.locator(".ref-detail")).to_contain_text("src/a.rs · líneas 3–9")
    assert page.url == url
    expect(page.locator(".part a.ref")).to_have_count(2)
    subtasks = page.get_by_test_id("review-subtasks")
    subtasks.locator("summary").click()
    expect(subtasks.locator("li")).to_have_count(2)
    expect(subtasks.locator("li").first.locator("a.ref")).to_have_count(1)
    expect(subtasks.locator("li").last.locator(".ref")).to_have_count(0)
    expect(subtasks.locator("li").last).to_contain_text("<script>")
    assert page.locator(".review-result .summary").first.evaluate(
        "p => p.clientHeight < 3 * parseFloat(getComputedStyle(p).lineHeight)")
    subtasks.evaluate("el => el.scrollIntoView({block: 'center'})")
    page.screenshot(path=shots / "delegation.png")
    expect(page.locator(".ref.unknown")).to_have_text("F9:H9")
    page.get_by_text("Omitido (1)").click()
    expect(page.locator(".review-result")).to_contain_text("Cargo.lock · archivo de dependencias")
    page.get_by_text("Verificación", exact=True).click()
    expect(page.locator(".review-result")).to_contain_text("Referencia descartada: risks[0] · F9:H9")
    expect(page.locator(".review-result")).to_contain_text("reparación de formato")
    page.close()

    # 4b. Sin barra en el borde exterior (TK #11): con la ventana baja, el documento
    # no se desplaza; desplaza el área de contenido y el cierre queda visible.
    page = native_panel(browser, snapshot_of(3, task("t1", "Revisar", attempt("a1", 1, "completed", None, result=review))))
    page.set_viewport_size({"width": 848, "height": 380})
    layout = page.evaluate("""() => {
        const doc = document.documentElement;
        const conv = document.querySelector('.tab-body');
        const before = conv.scrollTop;
        conv.scrollTop = 9999;
        return {
            doc_overflows: doc.scrollHeight > doc.clientHeight || doc.scrollWidth > doc.clientWidth,
            conv_scrollable: conv.scrollHeight > conv.clientHeight,
            conv_scrolled: conv.scrollTop > before,
        };
    }""")
    assert layout["conv_scrollable"] and layout["conv_scrolled"], layout
    assert not layout["doc_overflows"], layout
    expect(page.get_by_test_id("panel:close")).to_be_visible()
    page.screenshot(path=str(shots / "panel-ventana-baja.png"))
    page.close()

    # 5. Error clasificado → acción «Abrir ajustes»; guardar clave vacía el campo y llega al host.
    page = native_panel(
        browser,
        snapshot_of(3, task("t1", "Revisar", attempt("a1", 1, "failed", None, error_code="auth_required"))),
    )
    expect(page.get_by_text("Falta la clave del proveedor.")).to_be_visible()
    page.get_by_role("button", name="Abrir ajustes").click()
    expect(page.get_by_role("heading", name="Revisión de cambios")).to_be_visible()
    page.locator("#secret").fill(SECRET)
    page.get_by_role("button", name="Guardar clave").click()
    expect(page.get_by_text("Clave guardada.", exact=True)).to_be_visible()
    assert args_of(page, "save_credential") == {"reference": "demo", "secret": SECRET}
    expect(page.locator("#secret")).to_have_value("")
    assert SECRET not in page.evaluate("document.documentElement.outerHTML + document.body.innerText")
    page.close()

    # 5b. Catálogo de modelos evaluados: se lista y al elegirlo copia sus parámetros al formulario.
    page = native_panel(browser, snapshot_of(1))
    expect(page.get_by_text("El modelo configurado no está en el catálogo de evaluados.")).to_be_visible()
    expect(page.get_by_test_id("panel:catalog-use")).to_contain_text("certified-1")
    page.get_by_test_id("panel:catalog-use").click()
    expect(page.locator("#model")).to_have_value("certified-1")
    expect(page.locator("#context")).to_have_value("128000")
    page.close()

    # Conversación real: proveedor configurado en Ajustes, modelos del listado y respuesta con streaming.
    page = native_panel(browser, snapshot_of(1))
    settings_tab(page, "provider")
    expect(page.get_by_test_id("chat-key-state")).to_contain_text("Sin clave guardada")
    page.get_by_test_id("chat-kind").select_option("anthropic")
    expect(page.get_by_test_id("chat-kind")).to_contain_text("Anthropic (API)")
    expect(page.get_by_test_id("chat-url")).to_have_value("https://api.anthropic.com/v1")
    # Una URL personalizada sobrevive al cambio de familia y se puede restaurar.
    page.get_by_test_id("chat-url").fill("https://proxy.example.test/v1")
    page.get_by_test_id("chat-kind").select_option("ollama")
    expect(page.get_by_test_id("chat-url")).to_have_value("https://proxy.example.test/v1")
    page.get_by_test_id("chat-url-reset").click()
    expect(page.get_by_test_id("chat-url")).to_have_value("http://127.0.0.1:11434")
    expect(page.get_by_test_id("chat-url-reset")).to_have_count(0)
    page.get_by_test_id("chat-kind").select_option("gemini")
    expect(page.get_by_test_id("chat-url")).to_have_value("https://generativelanguage.googleapis.com/v1beta")
    page.get_by_test_id("chat-load-models").click()
    expect(page.get_by_test_id("chat-status")).to_contain_text("clave")  # sin clave: error de autenticación
    page.get_by_test_id("chat-key").fill("clave-de-prueba")
    page.get_by_test_id("chat-load-models").click()
    expect(page.get_by_test_id("chat-status")).to_contain_text("2 modelos")
    page.get_by_test_id("chat-model").select_option("gemini-2.5-flash")
    page.screenshot(path=shots / "chat-provider.png", full_page=True)
    page.get_by_test_id("chat-save").click()
    expect(page.get_by_test_id("chat-key-state")).to_contain_text("Hay una clave guardada")
    # Cuenta de ChatGPT: sin URL ni clave; se cancela, se inicia sesión, se eligen modelos y se cierra.
    page.get_by_test_id("chat-kind").select_option("chat_gpt")
    expect(page.get_by_test_id("chat-kind")).to_contain_text("ChatGPT (tu cuenta)")
    expect(page.get_by_test_id("chat-url")).to_have_count(0)
    expect(page.get_by_test_id("chat-key")).to_have_count(0)
    page.evaluate("window.backend.holdLogin = true")
    page.get_by_test_id("chatgpt-login").click()
    expect(page.get_by_test_id("chatgpt-waiting")).to_be_visible()
    page.get_by_test_id("chatgpt-cancel").click()
    expect(page.get_by_test_id("chatgpt-login")).to_be_visible()
    page.evaluate("window.backend.holdLogin = false")
    page.get_by_test_id("chatgpt-login").click()
    expect(page.get_by_test_id("chatgpt-welcome")).to_contain_text("tu plan de ChatGPT")
    page.get_by_test_id("chatgpt-welcome-ok").click()
    expect(page.get_by_test_id("chatgpt-welcome")).to_be_hidden()
    expect(page.get_by_test_id("chatgpt-account")).to_contain_text("persona@example.com")
    expect(page.get_by_test_id("chat-model")).to_have_value("gpt-plan")
    expect(page.get_by_test_id("chat-model")).to_contain_text("GPT mini")
    page.get_by_test_id("chatgpt-usage").click()
    assert page.evaluate("window.backend.usageOpened") == 1
    page.screenshot(path=shots / "chatgpt.png", full_page=True)
    page.get_by_test_id("chat-save").click()
    chat_view(page)
    expect(page.get_by_test_id("panel:chatgpt-strip")).to_contain_text("Usando tu plan de ChatGPT")
    settings_tab(page, "provider")
    page.get_by_test_id("chatgpt-logout").click()
    expect(page.get_by_test_id("chatgpt-status")).to_contain_text("Sesión cerrada")
    expect(page.get_by_test_id("chatgpt-another")).to_be_visible()
    chat_view(page)
    expect(page.get_by_test_id("panel:chatgpt-strip")).to_have_count(0)
    settings_tab(page, "provider")
    # De vuelta a la API key: la clave de antes sigue guardada.
    page.get_by_test_id("chat-kind").select_option("gemini")
    expect(page.get_by_test_id("chat-key-state")).to_contain_text("Hay una clave guardada")
    page.get_by_test_id("chat-model").fill("gemini-2.5-flash")
    page.get_by_test_id("chat-save").click()
    assert "clave-de-prueba" not in page.content()
    # La clave es de su dirección: con otra se avisa que no se envía, y volver la recupera.
    expect(page.get_by_test_id("chat-key-state")).to_contain_text("para https://generativelanguage.googleapis.com")
    page.get_by_test_id("chat-url").fill("https://otro.example.test/v1")
    expect(page.get_by_test_id("chat-key-state")).to_contain_text("no se envía a esta dirección")
    page.get_by_test_id("chat-url-reset").click()
    expect(page.get_by_test_id("chat-key-state")).to_contain_text("Hay una clave guardada para")
    # Borrarla pide confirmación y no toca lo que se está escribiendo.
    page.get_by_test_id("chat-key-forget").click()
    page.get_by_test_id("confirm-yes").click()
    expect(page.get_by_test_id("chat-key-state")).to_contain_text("Sin clave guardada")
    expect(page.get_by_test_id("chat-key-forget")).to_have_count(0)
    expect(page.get_by_test_id("chat-model")).to_have_value("gemini-2.5-flash")
    saved_args = args_of(page, "chat_set_config", 1)
    assert saved_args["config"] == {"kind": "gemini", "base_url": "https://generativelanguage.googleapis.com/v1beta", "model": "gemini-2.5-flash"}, saved_args
    page.evaluate("window.backend.chat.hold = true")
    chat_view(page)
    page.get_by_role("button", name="Nueva conversación").click()
    page.locator("#chat-input").fill("Hola")
    page.get_by_role("button", name="Enviar").click()
    expect(page.get_by_test_id("panel:chat-draft")).to_contain_text("Hola, soy Boetos.")
    # La herramienta se dibuja como nota aparte, no como parte del texto del agente.
    expect(page.get_by_test_id("panel:chat-draft").get_by_test_id("tool-note")).to_have_text("Listar agentes")
    assert "\u2699" not in page.get_by_test_id("panel:chat-draft").locator(".md p").all_inner_texts().__str__()
    assert page.evaluate("localStorage.getItem('boetos:chat-phase')") == "tool"
    page.screenshot(path=shots / "chat-streaming.png")
    # El avatar refleja la respuesta: escribiendo mientras llega texto.
    page.evaluate("window.backend.chat.hold = false; window.backend.chat.release()")
    page.wait_for_function("localStorage.getItem('boetos:chat-phase') === 'idle'")
    expect(page.get_by_test_id("panel:chat-draft")).to_have_count(0)
    expect(page.get_by_test_id("panel:message-list").locator("li")).to_have_count(2)
    expect(page.get_by_test_id("panel:message-list").locator("li").last).to_contain_text("Hola, soy Boetos.")
    expect(page.get_by_test_id("panel:message-list").locator("li").last.get_by_test_id("tool-note")).to_have_text("Listar agentes")
    page.screenshot(path=shots / "chat-tool-note.png")
    # Un agente abre un chat nuevo: el panel vuelve a pedir la lista sin cambiar la selección.
    listed = page.evaluate("invocations.filter((i) => i.command === 'list_conversations').length")
    page.evaluate("mockEvent('agent_inbox', {conversation_id: 'c-agente', speak: null})")
    page.wait_for_function(f"invocations.filter((i) => i.command === 'list_conversations').length > {listed}")
    assert count(page, "chat_reply") == 1
    page.screenshot(path=shots / "chat-reply.png")
    page.close()

    # Markdown completo y diagramas Mermaid (#77), con la misma CSP que la app.
    csp = json.loads((ROOT / "src-tauri" / "tauri.conf.json").read_text("utf-8"))["app"]["security"]["csp"]
    rich = "\n".join([
        "| Paso | Estado |", "|:--|--:|", "| **uno** | ok |", "",
        "- a", "  - b &amp; c", "- [x] hecho", "", "> cita", "",
        "[enlace](javascript:alert(1)) ![img](https://example.test/x.png)", "",
        "```mermaid", '%%{init: {"htmlLabels": true}}%%', "flowchart LR", "  A[Inicio] --> B{Fin}", "```", "",
        "```mermaid", "sequenceDiagram", "  Ana->>Beto: Hola", "```", "",
        "```mermaid", "esto no es un diagrama", "```", "",
        "```mermaid", "flowchart LR",
    ])
    convs = [{"id": "c1", "title": "Formato", "created_at": "2026-12-17T10:00:00Z"}]
    page = native_panel(browser, snapshot_of(1), conversations=convs, view=None, messages={"c1": [
        {"id": "m1", "conversation_id": "c1", "ordinal": 1, "role": "assistant", "content": rich}]})
    violations = []
    page.on("console", lambda m: violations.append(m.text) if "Content Security Policy" in m.text else None)

    def with_csp(route):
        response = route.fetch()
        route.fulfill(response=response, headers={**response.headers, "content-security-policy": csp})

    page.route("**/panel.html", with_csp)
    page.reload(wait_until="networkidle")
    body = page.get_by_test_id("panel:message-list").locator(".markdown")
    expect(body.locator("table th")).to_have_count(2)
    expect(body.locator("td strong")).to_have_text("uno")
    expect(body.locator("ul ul li")).to_have_text("b & c")
    expect(body.locator("li.task input")).to_be_checked()
    expect(body.locator("blockquote")).to_have_text("cita")
    expect(body.locator("a, script")).to_have_count(0)
    expect(body).to_contain_text("enlace (javascript:alert(1))")
    diagrams = body.get_by_test_id("diagram")
    expect(diagrams).to_have_count(3)  # el bloque sin cerrar queda como código
    drawn = body.get_by_role("img", name="Diagrama")
    expect(drawn).to_have_count(2, timeout=15_000)
    for index in range(2):
        # Se decodificó como imagen y sin HTML incrustado, que dentro de <img> no se vería.
        assert drawn.nth(index).evaluate("i => i.complete && i.naturalWidth > 50")
        assert "foreignObject" not in drawn.nth(index).evaluate("i => decodeURIComponent(i.src)")
    expect(diagrams.nth(2)).to_contain_text("No se pudo dibujar")
    expect(page.locator("body > [id^='dmermaid']")).to_have_count(0)
    page.screenshot(path=shots / "chat-markdown.png")
    diagrams.first.get_by_role("button", name="Ver código").click()
    expect(diagrams.first.locator("pre")).to_contain_text("flowchart LR")
    diagrams.first.get_by_role("button", name="Ver diagrama").click()
    expect(diagrams.first.get_by_role("img")).to_be_visible()
    assert not violations, violations
    page.close()

    # Bloque de preguntas (ask_user): paso a paso, ida y vuelta, resumen y un solo envío.
    page = native_panel(browser, snapshot_of(1), view=None)
    page.evaluate("""window.backend.chat.config = {kind: 'gemini', base_url: '', model: 'm'};
      window.backend.chat.ask = {questions: [
        {id: 'q1', header: 'Destino', question: '¿A dónde querés ir?', description: 'Elegí el tipo de lugar.', multiple: false,
         options: [{id: 'a1', label: 'Playa', description: 'Sol y mar', free: false}, {id: 'a2', label: 'Montaña', description: '', free: false},
                   {id: 'other', label: '', description: '', free: true}]},
        {id: 'q2', header: '', question: '¿Qué te gusta hacer?', description: '', multiple: true,
         options: [{id: 'a1', label: 'Caminar', description: '', free: false}, {id: 'a2', label: 'Comer', description: '', free: false},
                   {id: 'other', label: '', description: '', free: true}]}]};""")
    page.get_by_role("button", name="Nueva conversación").click()
    page.locator("#chat-input").fill("Armame un viaje")
    page.get_by_role("button", name="Enviar").click()
    flow = page.get_by_test_id("ask:flow")
    expect(flow).to_be_visible()
    expect(flow.get_by_test_id("ask:header")).to_have_text("Destino")
    expect(flow.get_by_test_id("ask:count")).to_have_text("1 de 2")
    # La última opción es siempre la respuesta libre; una pregunta simple usa radios.
    options = flow.get_by_test_id("ask:option")
    expect(options).to_have_count(3)
    expect(options.last).to_contain_text("Otra respuesta")
    expect(flow.locator("input[type=radio]")).to_have_count(3)
    page.wait_for_timeout(450)  # las capturas, sin la transición a medias
    page.screenshot(path=shots / "ask-step-1.png")
    # Obligatoria: sin elegir no avanza.
    flow.get_by_test_id("ask:next").click()
    expect(flow.get_by_role("alert")).to_be_visible()
    expect(flow).to_have_attribute("data-step", "q1")
    flow.get_by_text("Montaña").click()
    flow.get_by_test_id("ask:next").click()
    expect(flow).to_have_attribute("data-step", "q2")
    expect(flow.get_by_test_id("ask:header")).to_have_text("Pregunta 2")
    expect(flow.locator("input[type=checkbox]")).to_have_count(3)
    flow.get_by_text("Caminar").click()
    # Escribir en la respuesta libre la marca sola.
    flow.get_by_test_id("ask:other").fill("Sacar fotos")
    expect(flow.locator("input[type=checkbox]").last).to_be_checked()
    page.wait_for_timeout(450)  # las capturas, sin la transición a medias
    page.screenshot(path=shots / "ask-step-2.png")
    # Atrás conserva lo elegido; Alt+→ vuelve y también conserva.
    flow.get_by_test_id("ask:back").click()
    expect(flow).to_have_attribute("data-step", "q1")
    expect(flow.locator("input[type=radio]").nth(1)).to_be_checked()
    flow.locator(".qf-title").press("Alt+ArrowRight")
    expect(flow).to_have_attribute("data-step", "q2")
    expect(flow.get_by_test_id("ask:other")).to_have_value("Sacar fotos")
    assert page.evaluate("Object.keys(localStorage).some((k) => k.startsWith('boetos:ask:'))"), "el borrador debe guardarse"
    flow.get_by_test_id("ask:next").click()
    summary = flow.get_by_test_id("ask:summary")
    expect(summary).to_contain_text("Montaña")
    expect(summary).to_contain_text("Caminar · «Sacar fotos»")
    page.wait_for_timeout(450)  # las capturas, sin la transición a medias
    page.screenshot(path=shots / "ask-summary.png")
    # Desde el resumen se corrige una respuesta con el teclado (1 = primera opción).
    summary.locator("button").first.click()
    expect(flow).to_have_attribute("data-step", "q1")
    flow.locator(".qf-title").press("1")
    expect(flow.locator("input[type=radio]").first).to_be_checked()
    flow.locator(".qf-title").press("Enter")
    flow.get_by_test_id("ask:next").click()
    expect(summary).to_contain_text("Playa")
    assert count(page, "chat_reply") == 1
    flow.get_by_test_id("ask:send").click()
    # Un solo mensaje con todas las respuestas; el bloque queda en solo lectura.
    answered = page.get_by_test_id("ask:answered")
    expect(answered).to_be_visible()
    expect(answered).to_contain_text("Playa")
    expect(page.get_by_test_id("ask:flow")).to_have_count(0)
    sent = [i["args"]["content"] for i in page.evaluate("invocations") if i["command"] == "append_message"]
    assert len(sent) == 2 and sent[1].startswith("```boetos-answers\n"), sent
    payload = json.loads(sent[1].split("\n")[1])
    assert payload["answers"][0]["selected"] == ["Playa"] and payload["answers"][0]["other"] == "", payload
    assert payload["answers"][1]["selected"] == ["Caminar"] and payload["answers"][1]["other"] == "Sacar fotos", payload
    expect(page.get_by_test_id("ask:answer-card")).to_contain_text("Respondiste 2 preguntas")
    assert "boetos-answers" not in page.get_by_test_id("panel:message-list").inner_text()
    expect(page.get_by_test_id("panel:message-list").locator("li").last).to_contain_text("Gracias, con eso armo el plan.")
    assert not page.evaluate("Object.keys(localStorage).some((k) => k.startsWith('boetos:ask:'))"), "el borrador se borra al enviar"
    page.wait_for_timeout(450)  # las capturas, sin la transición a medias
    page.screenshot(path=shots / "ask-answered.png")
    # Con un bloque pendiente, un mensaje común lo descarta.
    page.locator("#chat-input").fill("Preguntame de nuevo")
    page.get_by_role("button", name="Enviar").click()
    expect(page.get_by_test_id("ask:flow")).to_have_count(1)
    page.locator("#chat-input").fill("Mejor otro día")
    page.get_by_role("button", name="Enviar").click()
    expect(page.get_by_test_id("ask:dismissed")).to_have_count(1)
    expect(page.get_by_test_id("ask:flow")).to_have_count(1)
    expect(page.get_by_test_id("ask:answered")).to_have_count(1)
    page.wait_for_timeout(450)  # las capturas, sin la transición a medias
    page.screenshot(path=shots / "ask-dismissed.png")
    page.close()

    # Propuesta del agente (servidor MCP con secreto): la persona decide en la tarjeta y el agente lo lee.
    page = native_panel(browser, snapshot_of(1), view=None)
    page.evaluate("""window.backend.chat.config = {kind: 'gemini', base_url: '', model: 'm'};
      window.backend.chat.proposal = {id: 'pp-1', kind: 'mcp_add', title: 'Agregar el servidor MCP «Git»',
        rows: [{label: 'Nombre', value: 'Git'}, {label: 'Se ejecutaré', value: 'uvx.exe mcp-server-git'}],
        warning: 'Va a ejecutar este programa con tus permisos.', secrets: ['TOKEN'], assign: false,
        buttons: ['apply', 'reject']};""")
    page.get_by_role("button", name="Nueva conversación").click()
    page.locator("#chat-input").fill("Agregé el servidor de git")
    page.get_by_role("button", name="Enviar").click()
    card = page.get_by_test_id("proposal:card")
    expect(card).to_contain_text("uvx.exe mcp-server-git")
    expect(card).to_contain_text("con tus permisos")
    # Sin el valor del secreto no se puede aprobar; rechazar siempre se puede.
    expect(page.get_by_test_id("proposal:apply")).to_be_disabled()
    expect(page.get_by_test_id("proposal:reject")).to_be_enabled()
    page.get_by_test_id("proposal:secret").fill("tok-123")
    page.get_by_test_id("proposal:assign").check()
    page.wait_for_timeout(450)
    page.screenshot(path=shots / "proposal-card.png")
    page.get_by_test_id("proposal:apply").click()
    resolve = args_of(page, "proposal_resolve")
    assert resolve["id"] == "pp-1" and resolve["decision"] == "apply" and resolve["assign"] is True, resolve
    # El host solo decide una tarjeta desde el chat que la mostró.
    assert resolve["conversationId"], resolve
    assert resolve["secrets"] == {"TOKEN": "tok-123"}, resolve
    sent = [i["args"]["content"] for i in page.evaluate("invocations") if i["command"] == "append_message"]
    assert sent[-1].startswith("```boetos-resolution\n") and "tok-123" not in sent[-1], sent[-1]
    expect(page.get_by_test_id("proposal:resolution")).to_contain_text("Aprobaste")
    expect(page.get_by_test_id("proposal:state")).to_contain_text("Servidor «x» registrado (id 7).")
    # El resultado se guarda en español para el modelo; con la app en inglés se lee en inglés.
    assert "Servidor «x» registrado" in sent[-1], sent[-1]
    page.evaluate("window.backend.language = 'en'; window.mockEvent('language_changed', null)")
    expect(page.get_by_test_id("proposal:state")).to_contain_text("You approved — Server “x” registered (id 7). It offers no tools.")
    page.evaluate("window.backend.language = 'es'; window.mockEvent('language_changed', null)")
    expect(page.get_by_test_id("proposal:state")).to_contain_text("Aprobaste")
    expect(page.get_by_test_id("panel:message-list").locator("li").last).to_contain_text("Hecho, gracias.")
    assert "boetos-resolution" not in page.get_by_test_id("panel:message-list").inner_text()
    # El cambio ya aplicado ofrece «Deshacer».
    page.get_by_test_id("proposal:undo").first.click()
    expect(page.get_by_text("Deshecho").first).to_be_visible()
    assert args_of(page, "setting_undo")["changeId"] == "ch-1"
    page.close()
    # Chat largo (TK #104): se dibuja lo último, y al subir se agrega lo anterior sin mover la lectura.
    convs = [{"id": "c1", "title": "Largo", "created_at": "2026-12-17T10:00:00Z"}]
    page = native_panel(browser, snapshot_of(1), conversations=convs, view=None, messages={"c1": [
        {"id": f"m{n}", "conversation_id": "c1", "ordinal": n, "role": "user" if n % 2 else "assistant",
         "content": f"Mensaje {n}" + "\n\notra línea" * (n % 4)} for n in range(1, 81)]})
    rows = page.locator('[data-testid="panel:message-list"] > li')
    expect(rows).to_have_count(30)
    expect(rows.last).to_contain_text("Mensaje 80")
    expect(rows.last).to_be_in_viewport()
    reading = rows.filter(has_text=re.compile(r"^\s*Mensaje 51\b"))
    page.evaluate("document.querySelector('.messages-scroll').scrollTop = 120")
    top = reading.bounding_box()["y"]
    expect(rows).to_have_count(60)
    page.wait_for_timeout(100)
    assert abs(reading.bounding_box()["y"] - top) < 3, (top, reading.bounding_box())
    # Volver arriba en cada cuadro, también mientras se agrega una tanda, no la deja detenida.
    # Hasta el primero y no una cantidad fija de cuadros: un equipo lento agrega de a un mensaje.
    page.reload(wait_until="networkidle")
    expect(rows).to_have_count(30)
    page.evaluate("""() => new Promise((done) => {
      const box = document.querySelector('.messages-scroll'), limit = performance.now() + 60000;
      const more = () => document.querySelector('[data-testid="panel:earlier"]') && performance.now() < limit;
      const top = () => { box.scrollTop = 0; if (more()) requestAnimationFrame(top); else done(); };
      top();
    })""")
    expect(rows).to_have_count(80)
    # También con el teclado, y al llegar al primero no queda nada por pedir.
    page.reload(wait_until="networkidle")
    expect(rows).to_have_count(30)
    page.get_by_test_id("panel:earlier").press("Enter")
    expect(rows).to_have_count(60)
    page.get_by_test_id("panel:earlier").press("Enter")
    expect(rows).to_have_count(80)
    expect(rows.first).to_contain_text("Mensaje 1")
    expect(page.get_by_test_id("panel:earlier")).to_have_count(0)
    # Abrir el historial antes de que el host avise que el panel está visible no lo cierra (TK #105).
    page.add_init_script("""(() => {
      const host = window.__TAURI_INTERNALS__, real = host.invoke;
      host.invoke = (command, ...rest) => command !== 'get_shell_snapshot' ? real(command, ...rest)
        : new Promise((done) => { window.releaseShell = () => done(real(command, ...rest)); });
    })()""")
    page.reload(wait_until="networkidle")
    page.get_by_test_id("panel:history-toggle").click()
    page.evaluate("window.releaseShell()")
    page.wait_for_timeout(200)
    expect(page.locator("#history-panel")).to_be_visible()
    # Al volver a mostrarlo, en cambio, empieza en el chat y listo para escribir.
    page.evaluate("mockEvent('window_visibility', {visible: false}); mockEvent('window_visibility', {visible: true})")
    expect(page.locator("#history-panel")).to_have_count(0)
    expect(page.locator("#chat-input")).to_be_focused()
    page.close()
    # Un comando en curso (TK #186), aprobado acá o en el teléfono, se ve en su chat y se puede detener.
    page = native_panel(browser, snapshot_of(1), conversations=[{"id": "c1", "title": "Proyecto", "created_at": "2026-12-17T10:00:00Z"}], view=None)
    running = page.get_by_test_id("panel:command-running")
    page.get_by_test_id("panel:history-toggle").click()
    page.get_by_role("button", name="Abrir la conversación Proyecto").click()
    wait_command(page, "orchestra_manage")
    expect(running).to_have_count(0)
    page.evaluate("window.backend.orch.commands = ['c1']; mockEvent('orchestra_changed', null)")
    expect(running).to_contain_text("Hay un comando en curso")
    page.get_by_test_id("panel:command-stop").click()
    assert args_of(page, "chat_cancel") == {"conversationId": "c1"}
    page.screenshot(path=shots / "command-running.png")
    page.evaluate("window.backend.orch.commands = []; mockEvent('orchestra_changed', null)")
    expect(running).to_have_count(0)
    page.close()
    # Niveles de aprobación (TK #94): el selector es de cada chat y no se mezcla entre ellos.
    page = native_panel(browser, snapshot_of(1), view=None)
    page.evaluate("window.backend.chat.config = {kind: 'gemini', base_url: '', model: 'm'}")
    level = page.get_by_test_id("panel:approval")
    expect(level).to_have_value("semi_automatic")
    # Sin un chat abierto se recuerda la elección y la recibe el que se crea al escribir.
    level.select_option("automatic")
    expect(page.get_by_test_id("panel:approval-hint")).to_contain_text("un texto ajeno")
    assert count(page, "set_conversation_approval") == 0
    page.locator("#chat-input").fill("Hola")
    page.get_by_role("button", name="Enviar").click()
    wait_command(page, "chat_reply")
    assert args_of(page, "set_conversation_approval") == {"conversationId": "c1", "level": "automatic"}
    expect(level).to_have_value("automatic")
    page.wait_for_timeout(450)
    page.screenshot(path=shots / "approval-automatic.png")
    page.get_by_role("button", name="Nueva conversación").click()
    expect(level).to_have_value("semi_automatic")
    level.select_option("manual")
    # El chat se crea al enviar, ya con el nivel elegido.
    page.locator("#chat-input").fill("Con cuidado")
    page.get_by_role("button", name="Enviar").click()
    expect(page.get_by_test_id("panel:message-list")).to_contain_text("Listo.")
    expect(level).to_have_value("manual")
    assert args_of(page, "set_conversation_approval", 1) == {"conversationId": "c2", "level": "manual"}
    page.get_by_test_id("panel:history-toggle").click()
    page.get_by_role("button", name="Abrir la conversación Hola").click()
    expect(level).to_have_value("automatic")

    # Semiautomático y Manual: varias tarjetas juntas; se deciden mientras el agente escribe, un
    # mensaje en el medio no las descarta y él sigue solo, una vez, cuando no queda ninguna.
    page.evaluate("""window.backend.chat.hold = true;
      const card = (id, title, buttons) => ({id, kind: 'action', title, rows: [{label: 'Texto', value: 'Largo '.repeat(400)}],
        warning: '', secrets: [], assign: null, buttons});
      window.backend.chat.proposal = [card('pa-1', 'Recordar: Uno', ['once', 'always', 'reject']),
        card('pa-2', 'Leer memorias', ['once', 'reject']), card('pp-old', 'Avisar', ['once', 'reject'])];""")
    replies, sent = count(page, "chat_reply"), count(page, "append_message")
    page.locator("#chat-input").fill("Guardá esto")
    page.get_by_role("button", name="Enviar").click()
    cards = page.get_by_test_id("proposal:card")
    expect(cards).to_have_count(3)
    expect(cards.nth(1).get_by_test_id("proposal:always")).to_have_count(0)
    cards.nth(0).get_by_test_id("proposal:always").click()
    expect(cards.nth(0).get_by_test_id("proposal:state")).to_contain_text("Permitiste siempre")
    assert args_of(page, "proposal_resolve")["decision"] == "always"
    # El agente todavía escribe: la decisión ya rige y el mensaje espera su turno.
    assert count(page, "append_message") == sent + 1
    page.screenshot(path=shots / "approval-cards.png")
    page.evaluate("window.backend.chat.hold = false; window.backend.chat.release()")
    expect(page.get_by_test_id("proposal:resolution")).to_have_count(1)
    cards.nth(1).scroll_into_view_if_needed()
    page.wait_for_timeout(200)
    before = page.evaluate("document.querySelector('.messages-scroll').scrollTop")
    expect(cards.nth(0).get_by_test_id("proposal:state")).to_contain_text("Permitiste siempre")
    cards.nth(1).get_by_test_id("proposal:reject").click()
    expect(page.get_by_test_id("proposal:resolution")).to_have_count(2)
    after = page.evaluate("document.querySelector('.messages-scroll').scrollTop")
    bottom = page.evaluate("(() => { const s = document.querySelector('.messages-scroll'); return s.scrollHeight - s.clientHeight; })()")
    assert after < bottom - 100, (before, after, bottom)  # la tarjeta que falta sigue a la vista
    assert count(page, "chat_reply") == replies + 1, "queda una tarjeta: el agente espera"
    # Una vencida lo dice y no traba a las demás.
    cards.nth(2).get_by_test_id("proposal:once").click()
    expect(cards.nth(2).get_by_test_id("proposal:state")).to_contain_text("venció")
    expect(page.get_by_test_id("panel:message-list").locator("li").last).to_contain_text("Hecho, gracias.")
    assert count(page, "chat_reply") == replies + 2
    # Otra tanda: escribir otra cosa la deja pendiente y se puede decidir después.
    page.evaluate("window.backend.chat.proposal = {...window.backend.chat.proposal[1], id: 'pa-3'}")
    page.locator("#chat-input").fill("Otra vez")
    page.get_by_role("button", name="Enviar").click()
    expect(cards).to_have_count(4)
    page.evaluate("window.backend.chat.proposal = null")
    page.locator("#chat-input").fill("¿Y el clima?")
    page.get_by_role("button", name="Enviar").click()
    expect(page.get_by_test_id("panel:message-list").locator("li").last).to_contain_text("Listo.")
    expect(cards.nth(3).get_by_test_id("proposal:once")).to_be_enabled()
    cards.nth(3).get_by_test_id("proposal:once").click()
    # Aprobada, pero falló: se ve como fallo y con su motivo, no como permitida.
    expect(cards.nth(3).get_by_test_id("proposal:state")).to_have_text("No se pudo aplicar — No se pudo crear el chat.")
    expect(cards.nth(3).get_by_test_id("proposal:state")).to_have_class(re.compile(r"\bfail\b"))
    # En inglés, lo que el host escribió solo para el agente queda plegado y no como resultado.
    page.evaluate("window.backend.language = 'en'; window.mockEvent('language_changed', null)")
    expect(cards.nth(3).get_by_test_id("proposal:state")).to_have_text("Could not apply — Could not create the chat.")
    expect(cards.nth(3).get_by_test_id("proposal:raw")).to_have_count(0)
    expect(cards.nth(1).get_by_test_id("proposal:state")).not_to_contain_text("Rechazada")
    raw = cards.nth(1).get_by_test_id("proposal:raw")
    expect(raw.get_by_text("Rechazada.")).to_be_hidden()
    raw.locator("summary").click()
    expect(raw.get_by_text("Rechazada.")).to_be_visible()
    page.close()
    # Cada chat por su lado (TK #96): mientras uno responde se puede usar otro.
    page = native_panel(browser, snapshot_of(1), view=None)
    page.evaluate("window.backend.chat.config = {kind: 'gemini', base_url: '', model: 'm'}; window.backend.chat.hold = true")
    draft, listed = page.get_by_test_id("panel:chat-draft"), page.get_by_test_id("panel:message-list").locator("li")
    page.locator("#chat-input").fill("Primero")
    page.get_by_role("button", name="Enviar").click()
    expect(draft).to_contain_text("soy Boetos.")
    # El lector de pantalla oye que responde; el borrador no se relee con cada fragmento.
    expect(page.get_by_test_id("panel:announce")).to_have_text("Pensando…")
    assert draft.get_attribute("aria-live") is None
    page.evaluate("window.firstReply = window.backend.chat.release; window.backend.chat.hold = false")
    page.get_by_role("button", name="Nueva conversación").click()
    expect(draft).to_have_count(0)
    page.locator("#chat-input").fill("Segundo")
    page.get_by_role("button", name="Enviar").click()
    expect(listed).to_have_count(2)
    expect(listed.last).to_contain_text("Listo.")
    page.get_by_test_id("panel:history-toggle").click()
    expect(page.get_by_test_id("panel:conversation-replying")).to_have_count(1)
    page.wait_for_timeout(300)
    page.screenshot(path=shots / "chat-parallel.png")
    page.get_by_role("button", name="Abrir la conversación Primero").click()
    expect(draft).to_contain_text("soy Boetos.")
    page.evaluate("window.backend.chat.deferStop = true")
    page.get_by_test_id("panel:chat-stop").click()
    assert args_of(page, "chat_cancel") == {"conversationId": "c1"}
    page.get_by_test_id("panel:history-toggle").click()
    page.get_by_role("button", name="Abrir la conversación Segundo").click()
    page.evaluate("window.backend.chat.deferStop = false; window.firstReply()")
    expect(page.get_by_test_id("panel:unread")).to_be_visible()
    expect(listed).to_have_count(2)
    # Si un chat no carga, no se ven los mensajes del otro y se reintenta ahí mismo.
    page.evaluate("window.backend.brokenMessages = true")
    page.get_by_test_id("panel:history-toggle").click()
    expect(page.get_by_test_id("panel:conversation-unread")).to_have_count(1)
    page.get_by_role("button", name="Abrir la conversación Primero").click()
    expect(page.get_by_test_id("panel:load-failed")).to_be_visible()
    expect(listed).to_have_count(0)
    page.screenshot(path=shots / "chat-load-failed.png")
    page.evaluate("window.backend.brokenMessages = false")
    page.get_by_test_id("panel:load-retry").click()
    expect(listed).to_have_count(2)
    expect(page.get_by_test_id("panel:unread")).to_have_count(0)
    # Lo escrito y sin enviar es de cada chat (TK #121), también el del que todavía no se creó.
    def go(name):
        page.get_by_test_id("panel:history-toggle").click()
        page.get_by_role("button", name=f"Abrir la conversación {name}").click()
    field = page.locator("#chat-input")
    field.fill("a medias en el primero")
    go("Segundo")
    expect(field).to_have_value("")
    field.fill("a medias en el segundo")
    page.get_by_role("button", name="Nueva conversación").click()
    expect(field).to_have_value("")
    field.fill("para uno nuevo")
    go("Primero")
    expect(field).to_have_value("a medias en el primero")
    go("Segundo")
    expect(field).to_have_value("a medias en el segundo")
    field.fill("")
    page.get_by_role("button", name="Nueva conversación").click()
    expect(field).to_have_value("para uno nuevo")
    field.fill("")
    go("Primero")
    field.fill("")
    # Al terminar, la respuesta usa lo que ya estaba dibujado: rehacerla trababa un instante.
    page.evaluate("window.backend.chat.hold = true")
    field.fill("Con marca")
    page.get_by_role("button", name="Enviar").click()
    expect(draft).to_contain_text("soy Boetos.")
    page.evaluate("document.querySelector('[data-testid=\"panel:chat-draft\"] .markdown').marca = true")
    page.evaluate("window.backend.chat.hold = false; window.backend.chat.release()")
    expect(draft).to_have_count(0)
    assert page.evaluate("document.querySelector('.messages > li:last-child .markdown').marca === true")
    expect(listed).to_have_count(4)
    # Un fallo dice qué pasó y deja el motivo técnico a mano; el intento siguiente empieza limpio.
    page.evaluate("window.backend.chat.broken = 'causa=- finish=SAFETY'")
    field.fill("Algo que falla")
    page.get_by_role("button", name="Enviar").click()
    detail = page.get_by_test_id("panel:error-detail")
    expect(detail.locator("code")).to_be_hidden()
    detail.locator("summary").click()
    expect(detail).to_contain_text("finish=SAFETY")
    expect(listed.last).to_contain_text("Respuesta fallida")
    expect(listed.last).to_contain_text("Hola, soy Boetos.")
    expect(listed.last.get_by_test_id("panel:message-play")).to_have_count(0)
    page.screenshot(path=shots / "chat-error-detail.png")
    page.evaluate("window.backend.chat.broken = null")
    sent = count(page, "append_message")
    repeat = page.get_by_test_id("panel:reply-repeat")
    expect(repeat).to_have_text("Reintentar")
    repeat.click()
    expect(listed.last).to_contain_text("Respuesta reintentada.")
    expect(page.get_by_test_id("confirm")).to_be_hidden()
    assert count(page, "append_message") == sent
    expect(detail).to_have_count(0)
    expect(repeat).to_have_text("Regenerar")
    page.evaluate("window.backend.chat.priorEffect = true")
    repeat.click()
    expect(page.get_by_test_id("confirm-message")).to_contain_text("sin volver a ejecutar acciones")
    page.get_by_test_id("confirm-no").click()
    expect(listed.last).to_contain_text("Respuesta reintentada.")
    repeat.click()
    page.get_by_test_id("confirm-yes").click()
    expect(listed.last).to_contain_text("Versión regenerada.")
    assert args_of(page, "chat_repeat", count(page, "chat_repeat") - 1)["confirmEffects"] is True
    assert count(page, "append_message") == sent
    listed.last.get_by_role("button", name="Versión anterior").click()
    expect(listed.last).to_contain_text("Respuesta reintentada.")
    listed.last.get_by_role("button", name="Versión anterior").click()
    expect(listed.last).to_contain_text("Respuesta fallida")
    # Detener conserva el mismo texto y la marca al volver a abrir el chat.
    page.evaluate("window.backend.chat.hold = true")
    field.fill("Una respuesta detenida")
    page.get_by_role("button", name="Enviar").click()
    expect(draft).to_contain_text("Hola, soy Boetos.")
    page.get_by_test_id("panel:chat-stop").click()
    expect(listed.last).to_contain_text("Respuesta detenida")
    go("Segundo")
    go("Primero")
    expect(listed.last).to_contain_text("Respuesta detenida")
    expect(listed.last).to_contain_text("Hola, soy Boetos.")
    # Quien subió a leer no pierde el lugar cuando llega texto; un botón lo lleva a lo último.
    page.locator("#chat-input").fill("renglón\n" * 120)
    page.evaluate("window.backend.chat.hold = true")
    page.get_by_role("button", name="Enviar").click()
    expect(draft).to_be_visible()
    page.evaluate("document.querySelector('.messages-scroll').scrollTop = 0")
    latest = page.get_by_test_id("panel:to-latest")
    expect(latest).to_be_visible()
    page.evaluate("window.backend.chat.release()")
    expect(draft).to_have_count(0)
    page.wait_for_timeout(200)
    assert page.evaluate("document.querySelector('.messages-scroll').scrollTop") == 0
    page.screenshot(path=shots / "chat-latest.png")
    latest.click()
    expect(latest).to_have_count(0)
    # Demasiado largo en bytes: lo dice y no pierde el texto.
    page.evaluate("window.backend.chat.hold = false")
    page.locator("#chat-input").fill("ñ" * 40000)
    page.get_by_role("button", name="Enviar").click()
    expect(page.get_by_role("alert").filter(has_text="demasiado largo")).to_be_visible()
    assert len(page.locator("#chat-input").input_value()) == 40000
    page.close()
    # El panel tiene la entrada «Workflows» que abre su ventana (TK #57).
    page = native_panel(browser, snapshot_of(1), view=None)
    page.get_by_test_id("panel:workflows").click()
    assert args_of(page, "open_workflows") == {"workflowId": None}, args_of(page, "open_workflows")
    page.close()
    # Propuesta de workflow del agente (TK #56): resumen y permisos en la tarjeta,
    # y el enlace que abre la ventana de workflows en ese workflow (TK #57).
    page = native_panel(browser, snapshot_of(1), view=None)
    page.evaluate("""window.backend.chat.config = {kind: 'gemini', base_url: '', model: 'm'};
      window.backend.chat.proposal = {id: 'pp-wf', kind: 'workflow', title: 'Workflow «Aviso de correo nuevo»',
        rows: [{label: 'Id', value: 'correo_nuevo'}, {label: 'Resumen', value: 'Avisa cuando cambia el contador de correos sin leer.'},
               {label: 'Se dispara', value: 'Mide cada 10m y sigue solo si cambia.'},
               {label: 'Riesgo', value: 'máximo: solo avisa'}],
        warning: '', secrets: [], assign: null, buttons: ['apply', 'reject']};""")
    page.get_by_role("button", name="Nueva conversación").click()
    page.locator("#chat-input").fill("avisame cuando tenga correo nuevo")
    page.get_by_role("button", name="Enviar").click()
    card = page.get_by_test_id("proposal:card")
    assert card.get_attribute("data-kind") == "workflow", card.get_attribute("data-kind")
    expect(card).to_contain_text("Avisa cuando cambia el contador")
    expect(card).to_contain_text("solo avisa")
    expect(page.get_by_test_id("workflow:open-editor")).to_be_enabled()
    page.get_by_test_id("workflow:open-editor").click()
    assert args_of(page, "open_workflows") == {"workflowId": "correo_nuevo"}, args_of(page, "open_workflows")
    page.get_by_test_id("proposal:apply").click()
    resolve = args_of(page, "proposal_resolve")
    assert resolve["id"] == "pp-wf" and resolve["decision"] == "apply", resolve
    page.wait_for_timeout(450)
    page.screenshot(path=shots / "workflow-proposal-card.png")
    page.close()
    # Voz: motores intercambiables por lado, clave por motor y micrófono que deja el texto en el chat.
    page = native_panel(browser, snapshot_of(1))
    settings_tab(page, "voice")
    expect(page.get_by_test_id("voice-tts-engine")).to_have_value("system")
    expect(page.get_by_test_id("voice-tts-key")).to_have_count(0)
    page.get_by_test_id("voice-tts-engine").select_option("gemini")
    page.get_by_test_id("voice-tts-voice").fill("Puck")
    page.get_by_test_id("voice-tts-key").fill("clave-de-prueba")
    page.get_by_test_id("voice-stt-engine").select_option("gemini")
    page.get_by_test_id("voice-speak-replies").check()
    page.get_by_test_id("voice-silence").fill("0")
    page.get_by_test_id("voice-silence").dispatch_event("change")
    page.screenshot(path=shots / "voice-tab.png")
    page.get_by_test_id("voice-save").click()
    expect(page.get_by_test_id("voice-tts-forget")).to_be_visible()
    saved = [i for i in page.evaluate("invocations") if i["command"] == "voice_set_config"]
    assert saved[0]["args"]["engine"] == "gemini" and saved[0]["args"]["secret"] == "clave-de-prueba", saved
    assert saved[-1]["args"]["secret"] is None and saved[-1]["args"]["config"]["tts"] == {"engine": "gemini", "model": "", "voice": "Puck", "base_url": "", "executable": ""}, saved[-1]
    assert saved[-1]["args"]["config"]["stt"]["engine"] == "gemini" and saved[-1]["args"]["config"]["speak_replies"] is True
    chat_view(page)
    mic = page.get_by_test_id("panel:chat-mic")
    mic.click()
    expect(mic).to_have_attribute("aria-pressed", "true")
    # Transcripción en vivo: sin cortar la grabación, el campo se va llenando.
    expect(page.locator("#chat-input")).to_have_value("hola desde el micrófono", timeout=15000)
    expect(page.get_by_test_id("panel:listen-status")).to_be_visible()
    assert page.evaluate("localStorage.getItem('boetos:listening')") == "true", "el avatar debe enterarse de que se escucha"
    page.screenshot(path=shots / "voice-recording.png")
    page.locator("#chat-input").fill("")
    mic.click()
    expect(page.locator("#chat-input")).to_have_value("hola desde el micrófono")
    expect(mic).to_have_attribute("aria-pressed", "false")
    sent = page.evaluate("window.lastTranscribe")
    assert sent["mime"] == "audio/wav" and sent["data"].startswith("UklGR"), "la grabación debe viajar como WAV (RIFF)"
    page.wait_for_timeout(300)
    assert page.evaluate("localStorage.getItem('boetos:listening')") == "false"
    # Escucha activa: al oír la frase abre un mensaje y, tras el silencio, lo envía solo.
    settings_tab(page, "voice")
    page.get_by_test_id("voice-wake").fill("hola")
    page.get_by_test_id("voice-wake").dispatch_event("change")
    page.get_by_test_id("voice-silence").fill("1")
    page.get_by_test_id("voice-silence").dispatch_event("change")
    chat_view(page)
    before = len([i for i in page.evaluate("invocations") if i["command"] == "append_message"])
    page.get_by_test_id("panel:chat-listen").click()
    expect(page.get_by_test_id("panel:chat-listen")).to_have_attribute("aria-pressed", "true")
    page.screenshot(path=shots / "voice-listening.png")
    page.wait_for_function(
        "(n) => invocations.filter((i) => i.command === 'append_message').length > n", arg=before, timeout=40000)
    sent = [i for i in page.evaluate("invocations") if i["command"] == "append_message"][-1]["args"]["content"]
    assert "desde el micrófono" in sent, sent
    expect(page.get_by_test_id("panel:chat-listen")).to_have_attribute("aria-pressed", "true")
    page.get_by_test_id("panel:chat-listen").click()
    expect(page.get_by_test_id("panel:chat-listen")).to_have_attribute("aria-pressed", "false")
    # Push-to-talk (atajo global): apretar abre el micrófono; soltar envía lo dictado.
    sent_before = len([i for i in page.evaluate("invocations") if i["command"] == "append_message"])
    page.evaluate("mockEvent('push_to_talk', {pressed: true})")
    expect(page.get_by_test_id("panel:chat-mic")).to_have_attribute("aria-pressed", "true")
    page.wait_for_timeout(1500)
    page.evaluate("mockEvent('push_to_talk', {pressed: false})")
    page.wait_for_function(
        "(n) => invocations.filter((i) => i.command === 'append_message').length > n", arg=sent_before, timeout=20000)
    expect(page.get_by_test_id("panel:chat-mic")).to_have_attribute("aria-pressed", "false")
    # Web Speech API: con un reconocedor del navegador falso, la frase abre el mensaje y el silencio lo envía.
    settings_tab(page, "voice")
    page.get_by_test_id("voice-stt-engine").select_option("web-speech")
    expect(page.get_by_test_id("voice-stt-key")).to_have_count(0)
    page.get_by_test_id("voice-save").click()
    expect(page.get_by_role("status").filter(has_text="guard")).to_be_visible()
    page.get_by_test_id("voice-wake").fill("hola boetos")
    page.get_by_test_id("voice-wake").dispatch_event("change")
    page.evaluate("""() => { window.SpeechRecognition = window.webkitSpeechRecognition = class {
      // Dice la frase y, ya terminada la confirmación hablada de la app, el mensaje (lo que suene antes no cuenta).
      start() {
        const say = (text, ms) => setTimeout(() => this.onresult && this.onresult({results: [[{transcript: text}]]}), ms);
        // Las dos primeras sesiones (abrir y entrar en escucha) oyen la frase; la que se abre tras la confirmación oye solo el mensaje.
        window.sessions = (window.sessions || 0) + 1;
        this.t = window.sessions <= 2 ? [say('hola boetos', 400)] : [say('mandame un saludo', 4500)];
      }
      stop() {} abort() { (this.t || []).forEach(clearTimeout); } }; }""")
    chat_view(page)
    before = len([i for i in page.evaluate("invocations") if i["command"] == "append_message"])
    page.get_by_test_id("panel:chat-listen").click()
    page.wait_for_function(
        "(n) => invocations.filter((i) => i.command === 'append_message').length > n", arg=before, timeout=20000)
    sent = [i for i in page.evaluate("invocations") if i["command"] == "append_message"][-1]["args"]["content"]
    assert sent == "mandame un saludo", sent
    # Al oír la frase, la app lo confirma de viva voz en el idioma de la voz.
    spoken = [i["args"]["text"] for i in page.evaluate("invocations") if i["command"] == "voice_speak"]
    assert "Te estoy escuchando" in spoken, spoken
    page.get_by_test_id("panel:chat-listen").click()
    page.evaluate("window.SpeechRecognition = window.webkitSpeechRecognition = undefined")
    page.get_by_test_id("panel:chat-listen").click()
    expect(page.get_by_test_id("panel:voice-error")).to_contain_text("no está disponible")
    settings_tab(page, "voice")
    page.get_by_test_id("voice-stt-engine").select_option("gemini")
    page.get_by_test_id("voice-save").click()
    settings_tab(page, "voice")
    page.get_by_test_id("voice-stt-engine").select_option("whisper-local")
    expect(page.get_by_test_id("voice-stt-key")).to_have_count(0)
    page.get_by_test_id("voice-stt-executable-browse").click()
    expect(page.get_by_test_id("voice-stt-executable")).to_have_value("C:\\whisper\\elegido.exe")
    page.get_by_test_id("voice-stt-model-browse").click()
    expect(page.get_by_test_id("voice-stt-model")).to_have_value("C:\\whisper\\elegido.bin")
    page.get_by_test_id("voice-stt-executable").fill("C:\\\\whisper\\\\whisper-server.exe")
    page.get_by_test_id("voice-stt-model").fill("C:\\\\whisper\\\\ggml-base.bin")
    page.screenshot(path=shots / "voice-local.png", full_page=True)
    # Motor nativo de Windows: sin clave ni rutas, solo una ayuda sobre el idioma de voz instalado.
    page.get_by_test_id("voice-stt-engine").select_option("system")
    expect(page.get_by_test_id("voice-system-help")).to_contain_text("idioma de voz")
    expect(page.get_by_test_id("voice-stt-key")).to_have_count(0)
    expect(page.get_by_test_id("voice-stt-executable")).to_have_count(0)
    page.get_by_test_id("voice-stt-engine").select_option("whisper-local")
    page.get_by_test_id("voice-save").click()
    saved = [i for i in page.evaluate("invocations") if i["command"] == "voice_set_config"]
    local = saved[-1]["args"]["config"]["stt"]
    assert local["engine"] == "whisper-local" and local["executable"].endswith("whisper-server.exe") and local["model"].endswith("ggml-base.bin"), local
    page.close()
    # Escucha activa con el panel oculto (TK #80): sigue, responde por voz y solo la apaga la persona.
    page = native_panel(browser, snapshot_of(1))
    page.evaluate("window.backend.chat.config = {kind: 'gemini', base_url: '', model: 'm'}")
    settings_tab(page, "voice")
    for field, value in (("voice-wake", "hola"), ("voice-silence", "1")):
        page.get_by_test_id(field).fill(value)
        page.get_by_test_id(field).dispatch_event("change")
    chat_view(page)
    page.locator("#chat-input").fill("borrador a medias")
    listen_button = page.get_by_test_id("panel:chat-listen")
    spoke = "(text) => invocations.some((i) => i.command === 'voice_speak' && i.args.text.includes(text))"
    listen_button.click()
    page.evaluate("mockEvent('window_visibility', {visible: false})")
    page.wait_for_function("invocations.some((i) => i.command === 'append_message')", timeout=40000)
    expect(listen_button).to_have_attribute("aria-pressed", "true")
    sent = args_of(page, "append_message")["content"]
    assert "desde el micrófono" in sent and "borrador" not in sent, sent
    expect(page.locator("#chat-input")).to_have_value("borrador a medias")
    # La respuesta se dice aunque «Decir en voz alta las respuestas» esté apagado.
    assert page.evaluate("window.backend.voice.config.speak_replies") is False
    page.wait_for_function(spoke, arg="soy Boetos", timeout=10000)
    # Una propuesta pide abrir el panel; nada se aprueba por voz.
    page.evaluate("""window.backend.chat.proposal = {id: 'pp-voz', kind: 'mcp_add', title: 'Agregar Git', rows: [],
      warning: '', secrets: [], assign: null, buttons: ['apply', 'reject']}""")
    page.wait_for_function(spoke, arg="abrí el panel", timeout=60000)
    assert count(page, "proposal_resolve") == 0
    # Un fallo pasajero no la apaga: reintenta y se recupera.
    status = page.get_by_test_id("panel:listen-status")
    page.evaluate("window.backend.failTranscribe = 'provider_unavailable'")
    expect(status).to_have_attribute("data-status", "retrying", timeout=30000)
    expect(listen_button).to_have_attribute("aria-pressed", "true")
    page.evaluate("window.backend.failTranscribe = null")
    expect(status).not_to_have_attribute("data-status", "retrying", timeout=15000)
    expect(page.get_by_test_id("panel:voice-error")).to_have_count(0, timeout=30000)
    # El avatar la apaga.
    page.evaluate("window.dispatchEvent(new StorageEvent('storage', {key: 'boetos:stop-listening', newValue: '1'}))")
    expect(listen_button).to_have_attribute("aria-pressed", "false")
    expect(status).to_have_count(0)
    assert page.evaluate("localStorage.getItem('boetos:listening')") == "false"
    # Un fallo que impide seguir sí la detiene, y se avisa por voz.
    page.evaluate("mockEvent('window_visibility', {visible: true})")
    listen_button.click()
    expect(listen_button).to_have_attribute("aria-pressed", "true")
    page.evaluate("mockEvent('window_visibility', {visible: false})")
    # Recién con el panel oculto: con él visible, el fallo se muestra y no se dice.
    page.evaluate("window.backend.failTranscribe = 'auth_required'")
    page.wait_for_function(spoke, arg="se apagó", timeout=30000)
    expect(listen_button).to_have_attribute("aria-pressed", "false")
    page.evaluate("window.backend.failTranscribe = null")
    # La voz del sistema cuenta como activa hasta que el host dice que terminó, no por tiempo estimado.
    page.evaluate("window.backend.speaking = true; mockEvent('agent_inbox', {conversation_id: null, speak: 'Hola'})")
    page.wait_for_timeout(2500)
    expect(page.get_by_test_id("panel:voice-stop")).to_have_count(1)
    page.evaluate("window.backend.speaking = false")
    expect(page.get_by_test_id("panel:voice-stop")).to_have_count(0)
    # Un dictado suelto (sin escucha activa) sí se corta al ocultar.
    page.evaluate("mockEvent('window_visibility', {visible: true})")
    page.get_by_test_id("panel:chat-mic").click()
    expect(page.get_by_test_id("panel:chat-mic")).to_have_attribute("aria-pressed", "true")
    page.evaluate("mockEvent('window_visibility', {visible: false})")
    expect(page.get_by_test_id("panel:chat-mic")).to_have_attribute("aria-pressed", "false")
    page.close()
    # Motor del navegador con cortes de red (TK #83): un corte breve no pierde el mensaje.
    page = native_panel(browser, snapshot_of(1))
    page.evaluate("""() => {
      window.backend.chat.config = {kind: 'gemini', base_url: '', model: 'm'};
      window.backend.speaking = false;
      window.starts = 0;
      window.SpeechRecognition = window.webkitSpeechRecognition = class {
        start() { window.starts++; window.rec = this; if (window.offline) setTimeout(() => this.cut(), 20); }
        say(text) { this.onresult?.({results: [[{transcript: text}]]}); }
        cut() { this.onerror?.({error: 'network'}); this.onend?.(); }
        stop() { this.onend?.(); }
        abort() {}
      };
    }""")
    settings_tab(page, "voice")
    page.get_by_test_id("voice-stt-engine").select_option("web-speech")
    page.get_by_test_id("voice-save").click()
    expect(page.get_by_role("status").filter(has_text="guard")).to_be_visible()
    chat_view(page)
    page.get_by_test_id("panel:chat-listen").click()
    status = page.get_by_test_id("panel:listen-status")
    expect(status).to_have_attribute("data-status", "wake")
    page.evaluate("mockEvent('window_visibility', {visible: false})")

    def wake_up():
        page.evaluate("rec.say('hola boetos')")
        expect(status).to_have_attribute("data-status", "dictating")
        page.wait_for_timeout(2500)  # termina «te estoy escuchando» y su margen de eco

    wake_up()
    # Un resultado vacío no cuenta como voz: el mensaje sigue abierto pasado el silencio de envío.
    page.evaluate("rec.say('')")
    page.wait_for_timeout(3500)
    expect(status).to_have_attribute("data-status", "dictating")
    starts = page.evaluate("rec.say('contame un'); window.starts")
    page.evaluate("rec.cut()")
    page.wait_for_function("(n) => window.starts > n", arg=starts)
    page.evaluate("rec.say('chiste corto')")
    wait_command(page, "append_message")
    assert args_of(page, "append_message")["content"] == "contame un chiste corto", args_of(page, "append_message")
    page.wait_for_function(spoke, arg="soy Boetos", timeout=10000)
    page.wait_for_timeout(2500)
    # Sin red: lo entendido queda escrito, no se envía a medias, y se avisa. Al volver la red, sigue.
    wake_up()
    page.evaluate("rec.say('esto queda escrito'); window.offline = true; rec.cut()")
    page.wait_for_function(spoke, arg="quedó escrito", timeout=10000)
    expect(status).to_have_attribute("data-status", "retrying")
    expect(page.locator("#chat-input")).to_have_value("esto queda escrito")
    assert count(page, "append_message") == 1
    page.evaluate("window.offline = false")
    expect(status).to_have_attribute("data-status", "wake", timeout=15000)
    expect(page.get_by_test_id("panel:chat-listen")).to_have_attribute("aria-pressed", "true")
    page.close()
    # Memoria: categorías, vida mínima de 30 días, relaciones (grafo) y chat de origen.
    page = native_panel(browser, snapshot_of(1))
    settings_tab(page, "memory")
    expect(page.get_by_test_id("memory-list").locator("li")).to_have_count(3)
    page.get_by_test_id("memory-filter-project").click()
    expect(page.get_by_test_id("memory-list").locator("li")).to_have_count(1)
    expect(page.get_by_test_id("memory-list")).to_contain_text("Tauri")
    page.get_by_test_id("memory-filter-all").click()
    expect(page.get_by_test_id("memory-edge")).to_have_count(1)
    expect(page.get_by_test_id("memory-node")).to_have_count(2)
    page.screenshot(path=shots / "memory-list.png", full_page=True)
    page.get_by_test_id("memory-source").click()
    expect(page.locator("#chat-input")).to_be_visible()
    settings_tab(page, "memory")
    page.get_by_test_id("memory-new").click()
    page.get_by_test_id("memory-title").fill("Ana diseña el avatar")
    page.get_by_test_id("memory-content").fill("Ana es la diseñadora que hizo el avatar del robot.")
    page.get_by_test_id("memory-category").select_option("person")
    page.get_by_test_id("memory-form-keep").select_option("90")
    page.get_by_test_id("memory-save").click()
    expect(page.get_by_test_id("memory-list")).to_contain_text("Ana diseña el avatar")
    expect(page.get_by_test_id("memory-list").locator("li").first).to_contain_text("Lo agregaste vos")
    added = [i for i in page.evaluate("invocations") if i["command"] == "memory_manage" and i["args"]["request"]["action"] == "add"]
    assert added[0]["args"]["request"]["keep_days"] == 90, added
    page.get_by_test_id("memory-select").first.click()
    page.get_by_test_id("memory-link-to").select_option("m1")
    page.get_by_test_id("memory-relation").fill("trabaja en")
    page.get_by_test_id("memory-link").click()
    expect(page.get_by_test_id("memory-edge")).to_have_count(2)
    page.screenshot(path=shots / "memory-graph.png", full_page=True)
    page.get_by_test_id("memory-unlink").first.click()
    expect(page.get_by_test_id("memory-edge")).to_have_count(1)
    page.get_by_test_id("memory-delete").last.click()
    page.get_by_test_id("confirm-yes").click()
    expect(page.get_by_test_id("memory-list").locator("li")).to_have_count(3)
    page.close()
    # Skills: se instalan como texto, se listan y se eliminan con confirmación.
    page = native_panel(browser, snapshot_of(1))
    settings_tab(page, "skills")
    expect(page.get_by_test_id("skill-empty")).to_be_visible()
    page.get_by_test_id("skill-add").click()
    page.get_by_test_id("skill-name").fill("Estilo rioplatense")
    page.get_by_test_id("skill-text").fill("Respondé en español rioplatense, con voseo y sin vueltas.")
    page.screenshot(path=shots / "skills-form.png")
    page.get_by_test_id("skill-save").click()
    expect(page.get_by_test_id("skill-list")).to_contain_text("Estilo rioplatense")
    expect(page.get_by_test_id("skill-list")).to_contain_text("voseo")
    assert args_of(page, "skill_manage", 1)["request"]["action"] == "install"
    page.screenshot(path=shots / "skills-list.png")
    # Se edita y el texto anterior queda como versión.
    page.get_by_test_id("skill-edit").click()
    page.get_by_test_id("skill-list").get_by_role("textbox").fill("Texto nuevo")
    page.get_by_test_id("skill-edit-save").click()
    expect(page.get_by_test_id("skill-list")).to_contain_text("Texto nuevo")
    expect(page.get_by_test_id("skill-versions")).to_have_count(1)
    page.get_by_test_id("skill-remove").click()
    expect(page.get_by_test_id("confirm-yes")).to_be_visible()
    page.get_by_test_id("confirm-yes").click()
    expect(page.get_by_test_id("skill-empty")).to_be_visible()
    page.close()

    # Temas de personaje: elegir el predeterminado cambia los colores de la app en vivo; borrar uno propio pide confirmación.
    page = native_panel(browser, snapshot_of(1))
    settings_tab(page, "avatar")
    cards = page.get_by_test_id("theme-card")
    expect(cards).to_have_count(2)
    expect(page.locator("[data-theme-id='boetos-robot']").get_by_test_id("theme-default")).to_be_visible()
    # El integrado no se puede borrar; el de la persona sí.
    expect(page.locator("[data-theme-id='boetos-robot']").get_by_test_id("theme-delete")).to_have_count(0)
    assert page.evaluate("getComputedStyle(document.documentElement).getPropertyValue('--aqua').trim()") == "#a9f4dd"
    page.locator("[data-theme-id='naranja']").get_by_test_id("theme-use").click()
    expect(page.locator("[data-theme-id='naranja']").get_by_test_id("theme-default")).to_be_visible()
    page.wait_for_function("getComputedStyle(document.documentElement).getPropertyValue('--aqua').trim() === '#ff9a1f'")
    assert page.evaluate("document.documentElement.dataset.theme") == "naranja"
    # Los derivados que el tema no define se calculan a partir de su paleta.
    assert page.evaluate("getComputedStyle(document.documentElement).getPropertyValue('--bar').trim()").startswith("#")
    page.screenshot(path=shots / "theme-orange.png")
    page.locator("[data-theme-id='naranja']").get_by_test_id("theme-delete").click()
    page.get_by_test_id("confirm-yes").click()
    expect(cards).to_have_count(1)
    page.wait_for_function("getComputedStyle(document.documentElement).getPropertyValue('--aqua').trim() === '#a9f4dd'")
    assert args_of(page, "theme_manage", 2)["request"] == {"action": "delete", "id": "naranja"}
    page.close()

    # Selector con los personajes integrados reales: una tarjeta por personaje y su paleta al elegirlo.
    page = native_panel(browser, snapshot_of(1))
    real = builtin_theme_views()
    page.evaluate(f"backend.themes.list = backend.themes.list.slice(0, 1).concat({json.dumps(real)});")
    settings_tab(page, "avatar")
    page.get_by_test_id("theme-reload").click()
    expect(page.get_by_test_id("theme-card")).to_have_count(1 + len(real))  # el robot + los integrados con dibujo propio
    for view in real:
        page.locator(f"[data-theme-id='{view['id']}']").get_by_test_id("theme-use").click()
        page.wait_for_function("([c]) => getComputedStyle(document.documentElement).getPropertyValue('--aqua').trim() === c", arg=[view["palette"]["accent"]])
        expect(page.locator(f"[data-theme-id='{view['id']}']").locator(".theme-character svg")).to_have_count(1)
    page.locator("[data-testid='themes']").scroll_into_view_if_needed()
    page.screenshot(path=shots / "themes-picker.png")
    page.close()

    # Orquestación: actividad de subagentes, agente principal configurable, automatizaciones y skills propuestas.
    page = native_panel(browser, snapshot_of(1), view=None)
    page.get_by_test_id("panel:activity").click()
    expect(page.get_by_test_id("panel:live-count")).to_have_text("1")
    expect(page.get_by_test_id("activity-live")).to_contain_text("Buscar tres ideas para el avatar")
    expect(page.get_by_test_id("activity-live").get_by_test_id("run-tokens")).to_contain_text("≈12,3")
    expect(page.get_by_test_id("activity-recent").get_by_test_id("run-tokens")).to_have_text("850 tokens")
    page.get_by_test_id("activity-live").locator(".line").first.click()
    expect(page.get_by_test_id("run-usage")).to_contain_text("modelo-x")
    expect(page.get_by_test_id("run-usage")).to_contain_text("Aproximado")
    expect(page.locator(".detail ol")).to_contain_text("Voy a buscar la información.")
    expect(page.locator(".detail ol li[data-kind='action']")).to_contain_text("ListRuns")
    page.get_by_test_id("activity-recent").locator(".line").nth(1).click()
    expect(page.locator(".detail .fail")).to_contain_text("máximo de tokens")
    expect(page.locator(".detail")).to_have_count(1)
    expect(page.get_by_test_id("run-usage")).to_have_count(0)  # sin consumo registrado
    page.get_by_test_id("activity-goal").fill("Resumí las novedades")
    page.get_by_test_id("activity-start").click()
    assert args_of(page, "orchestra_manage", 1)["request"] == {"action": "start_run", "agent_id": "a-main", "goal": "Resumí las novedades"}
    expect(page.get_by_test_id("panel:live-count")).to_have_text("2")
    page.get_by_test_id("activity-live").get_by_test_id("activity-cancel").first.click()
    expect(page.get_by_test_id("panel:live-count")).to_have_text("1")
    # Recordatorios: el perdido se descarta directo y cancelar uno pendiente pide confirmación.
    reminders = page.get_by_test_id("reminders").locator("li")
    expect(reminders).to_have_count(2)
    expect(reminders.first).to_contain_text("Perdido")
    page.get_by_role("button", name="Descartar recordatorio perdido: Llamar al banco").press("Enter")
    expect(reminders).to_have_count(1)
    cancel = page.get_by_role("button", name="Cancelar recordatorio: Trámite")
    cancel.press("Enter")
    page.get_by_test_id("confirm-no").click()
    expect(reminders).to_have_count(1)
    cancel.press("Enter")
    page.get_by_test_id("confirm-yes").click()
    expect(reminders).to_have_count(0)
    page.screenshot(path=shots / "activity.png")
    page.get_by_test_id("panel:activity").click()
    expect(page.locator("#chat-input")).to_be_visible()

    settings_tab(page, "agents")
    expect(page.get_by_test_id("agent-list")).to_contain_text("principal")
    default = page.get_by_test_id("approval-default")
    expect(default).to_have_value("semi_automatic")
    default.select_option("manual")
    expect(page.get_by_test_id("approval-default-hint")).to_contain_text("también para leer")
    assert page.evaluate("backend.orch.default_approval") == "manual"
    # Un permiso «siempre» se ve y se retira.
    expect(page.get_by_test_id("approval-grants")).to_contain_text("Guardar recuerdos")
    page.screenshot(path=shots / "agents-approval.png")
    page.get_by_test_id("approval-revoke").click()
    expect(page.get_by_test_id("approval-grants")).to_have_count(0)
    page.get_by_test_id("agent-edit").first.click()
    expect(page.get_by_test_id("agent-form")).not_to_contain_text("Puede delegar")
    page.get_by_test_id("agent-prompt").fill("Sos Boetos. Respondé siempre con voseo.")
    page.get_by_test_id("agent-model").fill("modelo-especial")
    page.get_by_test_id("agent-save").click()
    saved = args_of(page, "orchestra_manage", page.evaluate("invocations.filter((i) => i.command === 'orchestra_manage').length") - 1)["request"]
    assert saved["action"] == "save_agent" and saved["agent"]["model"] == "modelo-especial", saved
    expect(page.get_by_test_id("agent-list")).to_contain_text("voseo")
    page.get_by_test_id("agent-new").click()
    page.get_by_test_id("agent-name").fill("Revisor")
    page.get_by_test_id("agent-prompt").fill("Revisás textos.")
    # Con perfil, el modelo lo define él y se guarda su id.
    page.get_by_test_id("agent-profile").select_option("predefined-rapido")
    expect(page.get_by_test_id("agent-model")).to_have_count(0)
    page.screenshot(path=shots / "agent-form.png")
    page.get_by_test_id("agent-save").click()
    saved = args_of(page, "orchestra_manage", page.evaluate("invocations.filter((i) => i.command === 'orchestra_manage').length") - 1)["request"]
    assert saved["agent"]["profile_id"] == "predefined-rapido", saved
    expect(page.get_by_test_id("agent-list")).to_contain_text("Revisor")
    page.get_by_test_id("agent-delete").last.click()
    page.get_by_test_id("confirm-yes").click()
    expect(page.get_by_test_id("agent-list")).not_to_contain_text("Revisor")

    settings_tab(page, "devices")
    box = page.get_by_test_id("remote-enabled")
    expect(box).not_to_be_checked()
    expect(page.get_by_test_id("remote-pair")).to_have_count(0)
    box.check()
    page.get_by_test_id("remote-pair").click()
    expect(page.get_by_test_id("remote-qr")).to_be_visible()
    page.screenshot(path=shots / "devices-qr.png")
    page.get_by_test_id("remote-pair-cancel").click()
    page.evaluate("window.backend.remote.pairing = {state: 'confirm', name: 'Teléfono', code: '042917'}")
    settings_tab(page, "system")
    settings_tab(page, "devices")
    expect(page.get_by_test_id("remote-code")).to_have_text("042917")
    page.screenshot(path=shots / "devices-confirm.png")
    page.get_by_test_id("remote-accept").click()
    expect(page.get_by_test_id("remote-devices")).to_contain_text("Teléfono")
    page.get_by_test_id("remote-forget").click()
    page.get_by_test_id("confirm-yes").click()
    expect(page.get_by_test_id("remote-empty")).to_be_visible()
    # Lo que un celular dejó en Automático se ve aunque ya esté olvidado, y se puede volver atrás.
    page.evaluate("window.backend.remote.levels = [{chat: 'c1', title: 'Informe', device: 'Teléfono', level: 'automatic'}]; mockEvent('remote_changed', null)")
    expect(page.get_by_test_id("remote-levels")).to_contain_text("Informe · Automático · Teléfono")
    page.screenshot(path=shots / "devices-levels.png")
    page.get_by_test_id("remote-reset-level").click()
    expect(page.get_by_test_id("remote-levels")).to_have_count(0)
    box.uncheck()
    expect(box).not_to_be_checked()

    settings_tab(page, "system")
    box = page.get_by_test_id("autostart")
    expect(box).not_to_be_checked()
    box.check()
    expect(box).to_be_checked()
    assert args_of(page, "set_autostart", 0) == {"enabled": True}
    page.screenshot(path=shots / "system-tab.png")
    box.uncheck()
    expect(box).not_to_be_checked()
    shortcut_settings(page, shots)
    limits_and_retention(page, shots)
    # Tamaño del panel: tamaños predefinidos y asas en los bordes.
    page.get_by_test_id("panel-size-large").click()
    page.wait_for_timeout(200)
    resized = [i for i in page.evaluate("invocations") if i["command"] == "plugin:window|set_size"]
    assert resized, "debe pedir el cambio de tamaño al host"
    assert page.evaluate("JSON.parse(localStorage.getItem('boetos.panel-size'))") == {"width": 1120, "height": 860}
    expect(page.get_by_test_id("size-error")).to_have_count(0)
    # Idioma: se elige en General, cambia todo en el momento y no pide configurar la revisión.
    page.evaluate("window.backend.failLanguage = true")
    page.get_by_test_id("language").select_option("en")
    expect(page.get_by_test_id("language-error")).to_contain_text("No se pudo guardar el idioma")
    expect(page.get_by_test_id("language")).to_have_value("es")
    page.evaluate("window.backend.failLanguage = false")
    page.get_by_test_id("language").select_option("en")
    expect(page.get_by_role("button", name="Settings", exact=True)).to_be_visible()
    expect(page.get_by_test_id("language-error")).to_have_count(0)
    expect(page.locator("html")).to_have_attribute("lang", "en")
    assert args_of(page, "set_language", 1) == {"language": "en"}
    expect(page.get_by_role("tab", name="Avatar")).to_be_visible()
    settings_tab(page, "avatar")
    expect(page.get_by_role("button", name="Play")).to_be_visible()
    page.get_by_label("Animation", exact=True).select_option("listening")
    expect(page.get_by_text("Microphone on (dictation or active listening)", exact=True)).to_be_visible()
    expect(page.locator(".exhibit-robot [role=img]")).to_have_accessible_name("Listening")
    # Guardar la revisión conserva el idioma vigente.
    settings_tab(page, "review")
    page.get_by_role("button", name="Save settings").click()
    expect(page.get_by_text("Settings saved.")).to_be_visible()
    assert args_of(page, "set_settings", 0)["settings"]["language"] == "en"
    expect(page.locator("html")).to_have_attribute("lang", "en")
    settings_tab(page, "system")
    page.get_by_test_id("language").select_option("es")
    expect(page.locator("html")).to_have_attribute("lang", "es")
    page.get_by_test_id("resize-se").dispatch_event("pointerdown", {"button": 0})
    grips = [i for i in page.evaluate("invocations") if i["command"] == "plugin:window|start_resize_dragging"]
    assert grips and grips[-1]["args"]["value"] == "SouthEast", grips
    page.screenshot(path=shots / "system-size.png")

    settings_tab(page, "projects")
    expect(page.get_by_test_id("project-list")).to_contain_text("D:/PROYECTOS/Agente")
    page.get_by_test_id("project-add").click()
    # La carpeta se elige con el explorador del sistema, sin escribir la ruta.
    page.get_by_test_id("project-path-browse").click()
    expect(page.get_by_test_id("project-path")).to_have_value("D:\\trabajo\\elegida")
    picked = args_of(page, "pick_path", 0)
    assert picked["mode"] == "folder", picked
    page.get_by_test_id("project-path").fill("carpeta/relativa")
    page.get_by_test_id("project-name").fill("Relativa")
    page.get_by_test_id("project-save").click()
    expect(page.get_by_test_id("project-error")).to_contain_text("ruta no es completa")
    page.get_by_test_id("project-path").fill("D:/trabajo/mi-app")
    page.screenshot(path=shots / "project-form.png")
    page.get_by_test_id("project-save").click()
    expect(page.get_by_test_id("project-list")).to_contain_text("D:/trabajo/mi-app")
    page.get_by_test_id("project-remove").last.click()
    page.get_by_test_id("confirm-yes").click()
    expect(page.get_by_test_id("project-list")).not_to_contain_text("mi-app")
    settings_tab(page, "triggers")
    missed = page.get_by_test_id("schedule-miss")
    expect(missed).to_be_visible()
    expect(missed).to_contain_text("Última omisión")
    expect(missed).to_contain_text("no había cupo de ejecuciones")
    missed.locator("..").locator("..").screenshot(path=shots / "schedule-miss.png")
    expect(page.get_by_test_id("trigger-pending")).to_contain_text("no se ejecuta hasta que lo apruebes")
    page.get_by_test_id("trigger-approve").click()
    expect(page.get_by_test_id("trigger-pending")).to_have_count(0)
    page.get_by_test_id("trigger-new").click()
    page.get_by_test_id("trigger-name").fill("Chequeo horario")
    # Escritor de cron: la frecuencia arma la expresión y se ve cuándo dispararía.
    page.get_by_test_id("cron-mode").select_option("minutes")
    page.get_by_test_id("cron-every").fill("30")
    expect(page.get_by_test_id("cron-expression")).to_have_value("*/30 * * * *")
    expect(page.get_by_test_id("cron-next").locator("li")).to_have_count(3)
    page.get_by_test_id("cron-mode").select_option("weekdays")
    page.get_by_test_id("cron-time").fill("08:15")
    expect(page.get_by_test_id("cron-expression")).to_have_value("15 8 * * 1-5")
    page.get_by_test_id("cron-expression").fill("*/5 * * * * *")
    expect(page.get_by_test_id("cron-too-frequent")).to_be_visible()
    expect(page.get_by_test_id("trigger-save")).to_be_disabled()
    page.get_by_test_id("cron-expression").fill("esto no es cron")
    expect(page.get_by_test_id("cron-invalid")).to_be_visible()
    expect(page.get_by_test_id("cron-mode")).to_have_value("custom")
    page.get_by_test_id("cron-expression").fill("1 0 1 * * *")
    expect(page.get_by_test_id("cron-next")).to_be_visible()
    page.get_by_test_id("trigger-prompt").fill("Revisá si hay algo pendiente.")
    page.screenshot(path=shots / "trigger-form.png")
    page.get_by_test_id("trigger-save").click()
    expect(page.get_by_test_id("trigger-list")).to_contain_text("Cron 1 0 1 * * *")
    saved = args_of(page, "orchestra_manage", page.evaluate("invocations.filter((i) => i.command === 'orchestra_manage').length") - 1)
    assert saved["request"]["trigger"]["cron"] == "1 0 1 * * *", saved
    page.get_by_test_id("trigger-toggle").first.click()
    triggers_before = page.get_by_test_id("trigger-delete").count()
    page.get_by_test_id("trigger-delete").last.click()
    expect(page.get_by_test_id("confirm")).to_be_visible()
    page.screenshot(path=shots / "confirm.png")
    page.get_by_test_id("confirm-no").click()
    expect(page.get_by_test_id("trigger-delete")).to_have_count(triggers_before)
    page.get_by_test_id("trigger-delete").last.click()
    page.get_by_test_id("confirm-yes").click()
    expect(page.get_by_test_id("trigger-list")).not_to_contain_text("Chequeo horario")

    page.evaluate("backend.skills.push({id: 'skill-ag', name: 'Evitar timeouts', instructions: 'Pedile menos pasos al modelo.', origin: 'agent', approved: false})")
    settings_tab(page, "skills")
    page.get_by_test_id("skill-approve").wait_for()
    expect(page.get_by_test_id("skill-list")).to_contain_text("propuesta")
    page.screenshot(path=shots / "skill-pending.png")
    page.get_by_test_id("skill-approve").click()
    expect(page.get_by_test_id("skill-approve")).to_have_count(0)
    assert args_of(page, "skill_manage", 1)["request"] == {"action": "approve", "id": "skill-ag"}
    page.close()
    # La administración local no debe iniciar programas al guardar ni aprobar al cerrar.
    page = native_panel(browser, snapshot_of(1))
    settings_tab(page, "mcp")
    page.get_by_test_id("mcp-add").click()
    page.get_by_test_id("mcp-name").fill("Eco local")
    page.get_by_test_id("mcp-version").fill("1.0")
    page.get_by_test_id("mcp-path").fill(r"C:\Program Files\nodejs\node.exe")
    page.get_by_test_id("mcp-args").fill("C:/Mis herramientas/eco.cjs\n--stdio")
    # El alta de un local queda aislada por defecto, con internet y sin carpetas.
    expect(page.get_by_test_id("mcp-network")).to_be_checked()
    page.get_by_test_id("mcp-folder-add").click()
    page.get_by_test_id("mcp-folder-0").fill("C:\\Mis documentos")
    page.get_by_test_id("mcp-folder-write-0").check()
    page.screenshot(path=shots / "mcp-register.png")
    page.get_by_test_id("mcp-save").click()
    expect(page.get_by_test_id("mcp-discover")).to_be_enabled()
    assert args_of(page, "mcp_manage", 1)["request"]["sandbox"] == {
      "network": True, "folders": [{"path": "C:\\Mis documentos", "write": True}]}
    assert args_of(page, "mcp_manage", 1)["request"]["args"] == ["C:/Mis herramientas/eco.cjs", "--stdio"]
    isolation = page.get_by_test_id("mcp-isolation")
    expect(isolation.locator("summary")).to_have_text("Aislado")
    isolation.locator("summary").click()
    expect(page.get_by_test_id("mcp-folder-0")).to_have_value("C:\\Mis documentos")
    # Una carpeta que el host rechaza se explica, y no se pierde lo que estaba.
    page.get_by_test_id("mcp-folder-0").fill("C:\\falta")
    page.get_by_test_id("mcp-isolation-save").click()
    expect(page.get_by_role("alert")).to_contain_text("no se puede permitir")
    assert args_of(page, "mcp_manage", 2)["request"]["action"] == "isolate"
    # Pasar a modo de confianza es explícito y avisa lo que implica.
    page.get_by_test_id("mcp-folder-0").fill("C:\\Mis documentos")
    page.get_by_test_id("mcp-isolated").uncheck()
    expect(isolation).to_contain_text("Sin aislamiento, el programa")
    page.get_by_test_id("mcp-isolation-save").click()
    expect(isolation.locator("summary")).to_have_text("Sin aislamiento")
    assert args_of(page, "mcp_manage", 3)["request"] == {"action": "isolate", "id": "local-test", "sandbox": None}
    page.get_by_test_id("mcp-isolated").check()
    page.get_by_test_id("mcp-isolation-save").click()
    expect(isolation.locator("summary")).to_have_text("Aislado")
    assert count(page, "mcp_manage") == 5
    page.get_by_test_id("mcp-discover").click()
    dialog = page.get_by_role("dialog")
    expect(dialog).to_contain_text("node.exe")
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    assert count(page, "mcp_manage") == 5
    assert count(page, "hide_panel") == 0
    page.get_by_test_id("mcp-discover").click()
    page.get_by_test_id("mcp-confirm").click()
    page.get_by_test_id("mcp-enable").click()
    expect(page.get_by_test_id("mcp-run")).to_have_count(0)
    page.get_by_test_id("mcp-assign").click()
    page.get_by_test_id("mcp-input").fill('{"text":"<b>prueba</b>"}')
    page.get_by_test_id("mcp-run").click()
    expect(dialog).to_contain_text("<b>prueba</b>")
    page.screenshot(path=shots / "mcp-review.png")
    page.keyboard.press("Escape")
    expect(page.get_by_role("alert")).to_have_text("Rechazada")
    assert args_of(page, "mcp_respond")["approve"] is False
    page.get_by_test_id("mcp-run").click()
    page.get_by_test_id("mcp-confirm").click()
    expect(page.get_by_test_id("mcp-result")).to_contain_text("<b>prueba</b>")
    expect(page.get_by_test_id("mcp-result").locator("b")).to_have_count(0)
    assert args_of(page, "mcp_respond", 1)["token"] != args_of(page, "mcp_respond")["token"]
    # Las skills aprobadas de un servidor también se ven y se revocan (TK #120).
    grants = page.get_by_test_id("mcp-grants")
    expect(grants).to_contain_text("Skill aprobada")
    grants.get_by_test_id("mcp-grant-revoke").nth(1).click()
    expect(grants).not_to_contain_text("Skill aprobada")
    expect(grants).to_contain_text("Docs / buscar")
    assert args_of(page, "mcp_grants", 1)["request"] == {"action": "revoke", "item_id": "srv", "tool": "skill://guia/SKILL.md", "skill": True}
    page.get_by_test_id("mcp-audit").locator("summary").click()
    expect(page.get_by_test_id("mcp-audit")).to_contain_text("Completada")
    expect(page.get_by_test_id("mcp-audit")).not_to_contain_text("prueba")
    page.get_by_test_id("mcp-audit").scroll_into_view_if_needed()
    page.screenshot(path=shots / "mcp-audit.png")
    page.set_viewport_size({"width": 360, "height": 620})
    page.locator(".mcp").evaluate("el => el.scrollTop = 0")
    assert page.locator(".mcp").evaluate("el => el.scrollWidth <= el.clientWidth")
    page.screenshot(path=shots / "mcp-narrow.png")
    page.evaluate("window.holdMcp = true")
    page.get_by_test_id("mcp-run").click()
    expect(dialog).to_be_visible()
    page.screenshot(path=shots / "mcp-review-narrow.png")
    page.get_by_test_id("mcp-confirm").click()
    page.wait_for_function("!!window.releaseMcp")
    page.get_by_test_id("mcp-revoke-active").click()
    expect(page.get_by_test_id("mcp-audit")).to_contain_text("Permiso revocado")
    expect(page.get_by_test_id("mcp-run")).to_have_count(0)
    page.get_by_test_id("mcp-remove").click()
    page.get_by_test_id("mcp-confirm").click()
    expect(page.get_by_test_id("mcp-discover")).to_have_count(0)
    expect(page.get_by_test_id("mcp-audit")).to_contain_text("Rechazada")
    page.close()

    # 5c. Perfiles y catálogo MCP (sección de Ajustes) contra el mock con las reglas de
    # profile_ipc.rs: predefinidos inmutables, alta con UUID, edición, temporal con prompt y
    # vencimiento, asignación y revocaciones (individual y global).
    page = native_panel(browser, snapshot_of(1))
    settings_tab(page, "profiles")
    page.wait_for_function("invocations.some((i) => i.command === 'list_profiles')")
    wait_command(page, "list_catalog")
    select = page.get_by_test_id("profile-select")
    expect(select).to_have_value("predefined-rapido")
    assert select.evaluate("el => [...el.options].map((o) => o.value)") == \
        ["predefined-rapido", "predefined-profundo"]
    # Los predefinidos se derivan del primer modelo evaluado: sin editar ni borrar.
    for predefined in ("predefined-rapido", "predefined-profundo"):
        select.select_option(predefined)
        expect(page.get_by_test_id("profile-edit")).to_have_count(0)
        expect(page.get_by_test_id("profile-delete")).to_have_count(0)

    # Alta de un permanente: el id lo genera la UI (UUID) y, al guardar, queda seleccionado.
    page.get_by_test_id("profile-new").click()
    expect(page.get_by_test_id("profile-kind")).to_have_value("permanent")
    page.get_by_test_id("profile-name").fill("Revisor")
    page.get_by_test_id("profile-save").click()
    wait_command(page, "create_profile")
    created = args_of(page, "create_profile")["profile"]
    assert re.fullmatch(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", created["id"]), created
    assert created["name"] == "Revisor" and created["kind"] == "permanent"
    assert created.get("prompt") is None and created.get("expires_at") is None
    options = page.evaluate("backend.profiles.options")
    assert any(o["provider_id"] == created["provider_id"] and o["model"] == created["model"] for o in options), created
    expect(select).to_have_value(created["id"])
    assert page.evaluate("backend.profiles.saved.map((p) => p.id)") == [created["id"]]

    # Asignación individual de fs-mcp al perfil seleccionado; el mismo botón revoca y
    # refleja el estado de la asignación con aria-pressed.
    toggle = page.get_by_test_id("profile-toggle").first
    expect(toggle).to_have_attribute("aria-pressed", "false")
    toggle.click()
    wait_command(page, "assign_catalog_item")
    expect(toggle).to_have_attribute("aria-pressed", "true")
    assert args_of(page, "assign_catalog_item") == {"profileId": created["id"], "itemId": "fs-mcp"}
    assert page.evaluate("backend.profiles.assignments") == [{"profile_id": created["id"], "item_id": "fs-mcp"}]
    page.screenshot(path=shots / "profiles.png")
    toggle.click()
    wait_command(page, "revoke_catalog_item")
    expect(toggle).to_have_attribute("aria-pressed", "false")
    assert args_of(page, "revoke_catalog_item") == {"profileId": created["id"], "itemId": "fs-mcp"}
    assert page.evaluate("backend.profiles.assignments") == []

    # Revocación global: quita el ítem de todos los titulares, predefinidos incluidos.
    select.select_option("predefined-rapido")
    expect(toggle).to_have_attribute("aria-pressed", "false")
    toggle.click()
    wait_command(page, "assign_catalog_item", 2)
    expect(toggle).to_have_attribute("aria-pressed", "true")
    assert args_of(page, "assign_catalog_item", 1) == {"profileId": "predefined-rapido", "itemId": "fs-mcp"}
    page.get_by_test_id("profile-global").first.click()
    page.get_by_test_id("confirm-yes").click()
    wait_command(page, "revoke_catalog_item_everywhere")
    expect(toggle).to_have_attribute("aria-pressed", "false")
    assert args_of(page, "revoke_catalog_item_everywhere") == {"itemId": "fs-mcp"}
    assert page.evaluate("backend.profiles.assignments") == []

    # Edición: identidad inmutable (mismo id en la ruta y en la entrada), nombre reemplazado.
    select.select_option(created["id"])
    page.get_by_test_id("profile-edit").click()
    page.get_by_test_id("profile-name").fill("Revisor fino")
    page.get_by_test_id("profile-save").click()
    wait_command(page, "update_profile")
    updated = args_of(page, "update_profile")
    assert updated["id"] == created["id"] and updated["profile"]["id"] == created["id"], updated
    assert updated["profile"]["name"] == "Revisor fino"

    # Temporal: prompt propio y vencimiento futuro; captura del formulario antes de guardar.
    page.get_by_test_id("profile-new").click()
    page.get_by_test_id("profile-kind").select_option("temporary")
    page.get_by_test_id("profile-name").fill("Revisor temporal")
    page.get_by_test_id("profile-prompt").fill("Revisá solo el diff adjunto.")
    expiry = (datetime.now() + timedelta(days=30)).strftime("%Y-%m-%dT%H:%M")
    page.get_by_test_id("profile-expiry").fill(expiry)
    page.screenshot(path=shots / "profile-form.png")
    page.get_by_test_id("profile-save").click()
    wait_command(page, "create_profile", 2)
    temporary = args_of(page, "create_profile", 1)["profile"]
    assert temporary["kind"] == "temporary", temporary
    assert temporary["name"] == "Revisor temporal"
    assert temporary["prompt"] == "Revisá solo el diff adjunto."
    expected = int(datetime.strptime(expiry, "%Y-%m-%dT%H:%M").timestamp())
    assert abs(temporary["expires_at"] - expected) <= 60, (temporary["expires_at"], expected)
    expect(select).to_have_value(temporary["id"])
    assert page.evaluate("backend.profiles.saved.map((p) => p.id)") == [created["id"], temporary["id"]]

    # Baja con confirmación: el temporal desaparece del selector; después, el permanente.
    select.select_option(temporary["id"])
    page.get_by_test_id("profile-delete").click()
    page.get_by_test_id("confirm-yes").click()
    wait_command(page, "delete_profile")
    assert args_of(page, "delete_profile") == {"id": temporary["id"]}
    expect(select.locator(f"option[value='{temporary['id']}']")).to_have_count(0)
    select.select_option(created["id"])
    page.get_by_test_id("profile-delete").click()
    page.get_by_test_id("confirm-yes").click()
    wait_command(page, "delete_profile", 2)
    assert args_of(page, "delete_profile", 1) == {"id": created["id"]}
    assert select.evaluate("el => [...el.options].map((o) => o.value)") == \
        ["predefined-rapido", "predefined-profundo"]
    page.close()

    # 6. Conversaciones nativas: lista (historial), mensajes, crear, enviar, mensaje del asistente y borrar.
    chat_user = {"id": "m1", "conversation_id": "c1", "ordinal": 1, "role": "user",
                 "content": "Prepará la revisión", "created_at": "2026-12-17T10:00:00Z"}
    page = native_panel(
        browser, snapshot_of(0), plans=[plan("p-conv")],
        conversations=[{"id": "c1", "title": "Diff del viernes", "created_at": "2026-12-17T10:00:00Z"}],
        messages={"c1": [chat_user]}, view=None,
    )
    # La conversación más nueva queda seleccionada y sus mensajes cargados.
    expect(page.locator(".messages li[data-role='user']")).to_contain_text("Prepará la revisión")
    assert args_of(page, "get_messages") == {"conversationId": "c1"}
    # Una conversación nueva empieza en blanco: se crea al enviar y toma el título del mensaje.
    page.get_by_test_id("panel:new-conversation").click()
    expect(page.locator(".messages")).to_have_count(0)
    assert count(page, "create_conversation") == 0
    # Enviar un mensaje de usuario.
    page.locator("#chat-input").fill("Hola Boetos")
    page.get_by_test_id("panel:chat-send").click()
    assert args_of(page, "append_message") == {"conversationId": "c2", "content": "Hola Boetos"}
    assert args_of(page, "create_conversation") == {"title": "Hola Boetos"}
    expect(page.locator(".messages li[data-role='user']")).to_contain_text("Hola Boetos")
    # El mensaje del asistente llega por el evento, no por un comando.
    messages_before = count(page, "get_messages")
    page.evaluate(
        "mockEvent('conversation_message', {id: 'm2', conversation_id: 'c2', ordinal: 2,"
        " role: 'assistant', content: 'Listo: **resumen** de la revisión.', created_at: '2026-12-17T10:05:00Z'})"
    )
    expect(page.locator(".messages li[data-role='assistant']")).to_contain_text("resumen")
    assert count(page, "get_messages") == messages_before
    # Reintentar el mismo mensaje no duplica (dedupe por id).
    page.evaluate(
        "mockEvent('conversation_message', {id: 'm2', conversation_id: 'c2', ordinal: 2,"
        " role: 'assistant', content: 'Listo: **resumen** de la revisión.', created_at: '2026-12-17T10:05:00Z'})"
    )
    expect(page.locator(".messages li[data-role='assistant']")).to_have_count(1)
    # Iniciar una revisión desde Ajustes la vincula con attach_task.
    settings_tab(page, "review")
    page.locator("#patch").fill("diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n")
    page.get_by_role("button", name="Preparar revisión").click()
    expect(page.locator(".privacy")).to_be_visible()
    page.evaluate("backend.started = {task_id: 't-new', attempt_id: 'a-new'}")
    page.locator(".privacy").get_by_role("button", name="Enviar", exact=True).click()
    assert args_of(page, "attach_task") == {"conversationId": "c2", "taskId": "t-new"}
    page.evaluate(
        "mockEvent('conversation_message', {id: 'm3', conversation_id: 'c2', ordinal: 3,"
        " role: 'assistant', content: 'La revisión terminó.', created_at: '2026-12-17T10:09:00Z'})"
    )
    chat_view(page)
    expect(page.locator(".messages li[data-role='assistant']", has_text="La revisión terminó.")).to_be_visible()
    # Borrar desde el historial, con confirmación; las tareas quedan.
    page.get_by_test_id("panel:history-toggle").click()
    page.get_by_test_id("panel:conversation-delete").first.click()
    page.get_by_test_id("confirm-yes").click()
    assert args_of(page, "delete_conversation", 0) == {"conversationId": "c2", "deleteTasks": False}
    page.keyboard.press("Escape")
    expect(page.locator(".messages")).to_have_count(0)
    page.close()
    # 7. «Repetir revisión»: prepare_review con el mismo diff y retry_task con el task_input nuevo.
    t9 = task("t9", "Revisar el diff", [attempt("a9", 1, "cancelled")])
    page = native_panel(browser, snapshot_of(1, t9), plans=[plan("p-retry"), plan("p-retry-2")])
    expect(page.locator(".submitted")).to_contain_text("Revisar el diff")
    # Sin diff en la sesión no se puede repetir: se avisa y se ofrece crear una tarea nueva.
    page.get_by_role("button", name="Repetir revisión").click()
    expect(page.get_by_text("No se conserva el diff de esta revisión en esta sesión. Prepará una tarea nueva.")).to_be_visible()
    page.locator(".host-error.inline").get_by_role("button", name="Nueva tarea").click()
    expect(page.get_by_role("heading", name="Revisar un diff")).to_be_visible()
    expect(page.get_by_text("No se conserva el diff de esta revisión en esta sesión. Prepará una tarea nueva.")).to_have_count(0)
    # Con el diff cargado: Repetir revisión → privacidad → retry_task con el plan nuevo intacto.
    page.locator("#patch").fill("diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n")
    page.locator(".history li button", has_text="Revisar el diff").click()
    expect(page.get_by_role("button", name="Repetir revisión")).to_be_enabled()
    page.get_by_role("button", name="Repetir revisión").click()
    expect(page.get_by_role("heading", name="Repetir revisión")).to_be_visible()
    expect(page.locator(".privacy")).to_be_visible()
    assert count(page, "retry_task") == 0
    page.evaluate("backend.started = {task_id: 't9', attempt_id: 'a10'}")
    page.get_by_role("button", name="Enviar", exact=True).click()
    assert args_of(page, "retry_task") == {"taskId": "t9", "input": plan("p-retry")["task_input"]}
    page.evaluate(
        "backend.tasks.t9 = task('t9', 'Revisar el diff', [attempt('a9', 1, 'cancelled'), attempt('a10', 2, 'queued')]);"
        "mockEvent('task_activity', ev(2, 't9', 'a10', 'queued'))"
    )
    expect(page.get_by_label("Intentos anteriores")).to_contain_text("Intento 1: Cancelado")
    # El intento reintentado termina; recién ahí «Repetir revisión» vuelve a estar disponible.
    page.evaluate(
        "backend.tasks.t9 = task('t9', 'Revisar el diff', [attempt('a9', 1, 'cancelled'), attempt('a10', 2, 'cancelled')]);"
        "mockEvent('task_activity', ev(3, 't9', 'a10', 'cancelled'))"
    )
    expect(page.get_by_role("button", name="Repetir revisión")).to_be_enabled()
    # retry_input_mismatch: error clasificado + acción «Nueva tarea».
    page.evaluate("backend.failRetry = true")
    page.get_by_role("button", name="Nueva tarea").click()
    page.locator(".history li button", has_text="Revisar el diff").click()
    page.get_by_role("button", name="Repetir revisión").click()
    expect(page.locator(".privacy")).to_be_visible()
    page.evaluate("backend.started = {task_id: 't9', attempt_id: 'a11'}")
    page.get_by_role("button", name="Enviar", exact=True).click()
    expect(page.get_by_text("El reintento debe usar el mismo pedido.")).to_be_visible()
    page.locator(".host-error.inline").get_by_role("button", name="Nueva tarea").click()
    expect(page.get_by_role("heading", name="Revisar un diff")).to_be_visible()
    expect(page.get_by_text("El reintento debe usar el mismo pedido.")).to_have_count(0)
    page.close()

    assert not rejected, sorted(set(rejected))
    assert not page_errors, page_errors
    file_changes(browser, shots)
    image_attachments(browser, shots)
    risk_review(browser)
    chat_goal(browser, shots)
    failed_reply_says_why(browser, shots)
    morning_briefing(browser)
    chat_lesson(browser)
    chat_widgets(browser)
    web_settings_and_sources(browser)
    cross_chat_memory(browser)
    browser.close()

print("ok; capturas en", shots)
