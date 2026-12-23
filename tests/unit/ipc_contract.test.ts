// Contrato de permisos del IPC (TK #97): lo que cada ventana llama tiene que estar declarado,
// registrado y permitido. El IPC simulado del e2e no puede detectar un permiso que falta en el host.
import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { test } from 'node:test';

const HOST = 'src-tauri';
const WINDOWS = ['avatar', 'panel', 'workflows'];
const read = (path: string) => readFileSync(path, 'utf8');
const unique = (names: Iterable<string>) => [...new Set(names)].sort();

/** Diferencias aceptadas, con su motivo. Una que ya no ocurre también hace fallar la prueba. */
const ACCEPTED: Record<string, string> = {
  'ui_settings_set: la ventana avatar lo llama sin permiso': '`pushUi` solo actúa en panel.html',
  'ui_settings_set: la ventana workflows lo llama sin permiso': '`pushUi` solo actúa en panel.html',
  'workflow_list_models: la ventana panel lo llama sin permiso': 'el formulario de respuesta comparte `SchemaField`, sin campos de modelo',
  'workflow_output_cap: la ventana panel lo llama sin permiso': 'igual que `workflow_list_models`',
  'preview_export_case: la ventana panel tiene permiso y no lo usa': 'falta su interfaz',
  'preview_export_case: ninguna ventana lo llama': 'falta su interfaz',
  'export_case: la ventana panel tiene permiso y no lo usa': 'falta su interfaz',
  'export_case: ninguna ventana lo llama': 'falta su interfaz',
};

/** Todo lo que se compara. Cada lista son nombres de comandos. */
interface Contract {
  /** Funciones con `#[tauri::command]`. */
  declared: string[];
  /** `generate_handler!`. */
  registered: string[];
  /** Manifiesto de `build.rs`: sin esto el comando no tiene permiso que conceder. */
  manifest: string[];
  /** Capabilities activas en `tauri.conf.json`. */
  enabled: string[];
  /** Por ventana: lo que su capability permite y lo que su código llama. */
  windows: Record<string, { allowed: string[]; called: string[] }>;
}

function declared(): string[] {
  const names: string[] = [];
  for (const file of readdirSync(`${HOST}/src`, { recursive: true, encoding: 'utf8' })) {
    if (!file.endsWith('.rs')) continue;
    for (const [, name] of read(`${HOST}/src/${file}`).matchAll(/#\[tauri::command[^\]]*\][\s\S]*?\bfn\s+(\w+)/g)) names.push(name);
  }
  return unique(names);
}

/** Primer argumento de cada `invoke(…)`: puede elegir entre varios comandos con un ternario. */
function invocations(source: string): { command: string; at: number }[] {
  const found: { command: string; at: number }[] = [];
  for (const match of source.matchAll(/\binvoke\s*(?:<|\()/g)) {
    let at = match.index + match[0].length - 1;
    if (source[at] === '<') {
      // Genéricos anidados: `invoke<Record<string, unknown>>(`.
      for (let depth = 0; at < source.length; at++) {
        if (source[at] === '<') depth++;
        else if (source[at] === '>' && --depth === 0) break;
      }
      at++;
    }
    if (source[at] !== '(') continue;
    let end = at + 1;
    for (let depth = 0; end < source.length; end++) {
      if ('([{'.includes(source[end])) depth++;
      else if (')]}'.includes(source[end]) && depth-- === 0) break;
      else if (source[end] === ',' && depth === 0) break;
    }
    const argument = source.slice(at + 1, end);
    // En un ternario, los literales de la condición no son comandos.
    const chosen = argument.includes('?') ? argument.slice(argument.indexOf('?')) : argument;
    const commands = [...chosen.matchAll(/'([a-z_]+)'/g)].map((literal) => literal[1]);
    if (!commands.length && !/^\s*\w+\s*:/.test(argument)) throw new Error(`invoke sin comando literal: ${argument}`);
    for (const command of commands) found.push({ command, at: match.index });
  }
  return found;
}

/** Módulos propios que alcanza la entrada de una ventana, con su texto. */
function modules(entry: string): Map<string, string> {
  const seen = new Map<string, string>();
  const visit = (path: string) => {
    if (seen.has(path)) return;
    const source = read(path);
    seen.set(path, source);
    for (const [, target] of source.matchAll(/(?:from|import)\s*\(?\s*'(\.[^']+)'/g)) {
      const base = resolve(dirname(path), target);
      const file = [base, `${base}.ts`].find((candidate) => /\.(ts|svelte)$/.test(candidate) && existsSync(candidate));
      if (file) visit(file);
    }
  };
  visit(resolve(entry));
  return seen;
}

/**
 * Comandos que llama una ventana. En un módulo compartido (`src/shared`) cuentan solo los de las
 * funciones exportadas que alguien más nombra: importar el archivo no es usarlo todo.
 */
function called(window: string): string[] {
  const names: string[] = [];
  const graph = modules(`src/${window}/main.ts`);
  for (const [path, source] of graph) {
    const shared = path.startsWith(resolve('src/shared')) && path.endsWith('.ts');
    for (const { command, at } of invocations(source)) {
      const owner = shared && [...source.slice(0, at).matchAll(/^(export )?(?:async )?(?:function|const|class) (\w+)/gm)].at(-1);
      const mentions = ([other, text]: [string, string]) =>
        [...text.matchAll(new RegExp(`\\b${owner && owner[2]}\\b`, 'g'))].length > (other === path ? 1 : 0);
      const used = !owner || !owner[1] || [...graph].some(mentions);
      if (used) names.push(command);
    }
  }
  return unique(names);
}

function load(): Contract {
  const handler = read(`${HOST}/src/shell.rs`).match(/generate_handler!\[([\s\S]*?)\]/)![1];
  const manifest = read(`${HOST}/build.rs`).match(/\.commands\(&\[([\s\S]*?)\]\)/)![1];
  return {
    declared: declared(),
    registered: [...handler.matchAll(/(\w+)\s*(?:,|$)/g)].map((match) => match[1]).sort(),
    manifest: [...manifest.matchAll(/"(\w+)"/g)].map((match) => match[1]).sort(),
    enabled: [...JSON.parse(read(`${HOST}/tauri.conf.json`)).app.security.capabilities].sort(),
    windows: Object.fromEntries(readdirSync(`${HOST}/capabilities`).map((file) => {
      const capability = JSON.parse(read(`${HOST}/capabilities/${file}`));
      const [window] = capability.windows;
      const allowed = capability.permissions.filter((name: string) => name.startsWith('allow-'))
        .map((name: string) => name.slice('allow-'.length).replaceAll('-', '_'));
      return [window, { allowed: allowed.sort(), called: called(window) }];
    })),
  };
}

/** Diferencias del contrato, una por línea; vacío si todo coincide. */
function problems(contract: Contract): string[] {
  const found: string[] = [];
  const missing = (from: string[], within: string[], what: string) => {
    for (const name of from) if (!within.includes(name)) found.push(`${name}: ${what}`);
  };
  missing(contract.declared, contract.registered, 'declarado pero no registrado en shell.rs');
  missing(contract.registered, contract.declared, 'registrado pero no declarado');
  missing(contract.registered, contract.manifest, 'falta en build.rs');
  missing(contract.manifest, contract.registered, 'está en build.rs pero no registrado');
  missing(Object.keys(contract.windows), contract.enabled, 'capability sin activar en tauri.conf.json');
  missing(contract.enabled, Object.keys(contract.windows), 'capability activada sin archivo');
  for (const [window, { allowed, called }] of Object.entries(contract.windows)) {
    missing(called, allowed, `la ventana ${window} lo llama sin permiso`);
    missing(allowed, called, `la ventana ${window} tiene permiso y no lo usa`);
    missing(allowed, contract.manifest, `permitido a ${window} pero no existe`);
  }
  const used = Object.values(contract.windows).flatMap((window) => window.called);
  missing(contract.registered, used, 'ninguna ventana lo llama');
  return found;
}

const contract = load();

test('comandos, permisos y llamadas de cada ventana coinciden', () => {
  assert.deepEqual(Object.keys(contract.windows).sort(), WINDOWS);
  assert.ok(contract.registered.length > 50 && contract.windows.panel.called.length > 40, 'no se leyeron los comandos');
  assert.deepEqual(problems(contract).sort(), Object.keys(ACCEPTED).sort());
});

test('detecta un permiso faltante, un comando sin registrar y uno fuera del manifiesto', () => {
  const broken = structuredClone(contract);
  broken.windows.workflows.allowed = broken.windows.workflows.allowed.filter((name) => name !== 'workflow_run');
  assert.deepEqual(problems(broken).filter((problem) => !(problem in ACCEPTED)), ['workflow_run: la ventana workflows lo llama sin permiso']);
  const unregistered = structuredClone(contract);
  unregistered.registered = unregistered.registered.filter((name) => name !== 'chat_reply');
  assert.ok(problems(unregistered).includes('chat_reply: declarado pero no registrado en shell.rs'));
  const outside = structuredClone(contract);
  outside.manifest = outside.manifest.filter((name) => name !== 'chat_reply');
  assert.ok(problems(outside).includes('chat_reply: falta en build.rs'));
});

test('lee el comando con genéricos anidados y con un ternario', () => {
  const source = "invoke<Record<string, X<Y>>>('uno'); invoke(on === 'si' ? 'dos' : 'tres', { a: 'no' })";
  assert.deepEqual(invocations(source).map(({ command }) => command), ['uno', 'dos', 'tres']);
});
