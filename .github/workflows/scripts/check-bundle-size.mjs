#!/usr/bin/env node
// Control de tamaño de bundle por ventana (PERF-02, fase 0).
// Docs/DEVELOPMENT_PLAN.md, primer incremento: CI de compilación con límite de
// tamaño de bundle. Docs/PERFORMANCE.md: "Tamaño de bundle por ventana —
// presupuesto acordado + 5 %".
//
// Uso:
//   node check-bundle-size.mjs --dist <dir> [--budgets <archivo.json>] [--entries avatar,panel]
//
// Cómo mide cada entrada (ventana):
// 1. Si existe <dist>/<entrada>/ como directorio, suma sus archivos
//    .js/.mjs/.css/.html/.woff/.woff2 (build con salida por carpeta).
// 2. Si existe <dist>/<entrada>.html (build Vite multipage actual: el build de
//    raíz con avatar.html y panel.html), suma ese HTML más todos los archivos
//    alcanzables desde él: `script src`, `link rel=modulepreload`,
//    `link rel=stylesheet` e imports estáticos (`import"./x.js"`,
//    `from"./x.js"`) resueltos en forma transitiva. Es lo que la ventana
//    descarga al abrirse; los chunks compartidos entre ventanas cuentan en
//    cada ventana que los carga (y una sola vez en el total del build).
//    Los imports dinámicos (secciones diferidas) no se cuentan.
//
// Comportamiento:
// - Publica la tabla en GITHUB_STEP_SUMMARY (y la imprime, para uso local).
// - Sin archivo de presupuestos: solo informa (no bloquea). Los presupuestos
//   se acuerdan con las mediciones de PERF-01 (Docs/LOCAL_MEASUREMENT_PHASE_0.md);
//   mientras no existan, no se inventan.
// - Con presupuestos (JSON {"avatar": <KiB>, "panel": <KiB>}): advierte al
//   superar el presupuesto y FALLA al superar presupuesto + 5 %.
import { appendFileSync, existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { dirname, extname, join, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

// PERF-02: "Presupuesto acordado + 5 %".
const BUDGET_OVERRUN_TOLERANCE = 0.05;
const COUNTED_EXTENSIONS = new Set(['.js', '.mjs', '.css', '.html', '.woff', '.woff2']);
const FOLLOWED_EXTENSIONS = new Set(['.js', '.mjs']);
// `import"./x.js"`, `import"./x.js"`, `from"./x.js"`, `from'./x.js'` (salida de Rollup).
const STATIC_IMPORT_RE = /(?:\bimport|\bfrom)\s*["'](\.{1,2}\/[^"']+)["']/g;

function parseArgs(argv) {
  const args = { entries: 'avatar,panel' };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--dist') args.dist = argv[++i];
    else if (a === '--budgets') args.budgets = argv[++i];
    else if (a === '--entries') args.entries = argv[++i];
    else {
      console.error(`Argumento desconocido: ${a}`);
      process.exit(2);
    }
  }
  if (!args.dist) {
    console.error('Falta --dist <directorio de salida del build del frontend>');
    process.exit(2);
  }
  if (!args.budgets) {
    const here = dirname(fileURLToPath(import.meta.url));
    args.budgets = join(here, '..', 'bundle-budgets.json');
  }
  args.entries = args.entries.split(',').map((s) => s.trim()).filter(Boolean);
  if (args.entries.length === 0) {
    console.error('Falta --entries (lista separada por comas, p. ej. avatar,panel)');
    process.exit(2);
  }
  return args;
}

function isCounted(file) {
  return COUNTED_EXTENSIONS.has(extname(file).toLowerCase());
}

function dirSize(dir) {
  let total = 0;
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    const st = statSync(path);
    if (st.isDirectory()) {
      total += dirSize(path);
    } else if (isCounted(path)) {
      total += st.size;
    }
  }
  return total;
}

// Referencias dentro del dist, aceptando "/assets/x.js" (base '/'),
// "./x.js" y "../x.js" (imports relativos entre chunks).
function resolveRef(distDir, fromFile, ref) {
  let clean = ref.split('?')[0].split('#')[0];
  if (clean.startsWith('/')) return resolve(distDir, `.${clean}`);
  return resolve(dirname(fromFile), clean);
}

function fileSize(path) {
  try {
    return statSync(path).size;
  } catch {
    return 0;
  }
}

// HTML y JS alcanzables desde un archivo inicial (transitivo por imports estáticos).
function reachableFrom(distDir, startFile) {
  const seen = new Set();
  const queue = [startFile];
  while (queue.length > 0) {
    const file = queue.pop();
    if (seen.has(file)) continue;
    seen.add(file);
    if (!FOLLOWED_EXTENSIONS.has(extname(file).toLowerCase())) continue;
    let text;
    try {
      text = readFileSync(file, 'utf8');
    } catch {
      console.log(`::warning::No se pudo leer "${file}" referenciado por el build.`);
      continue;
    }
    for (const match of text.matchAll(STATIC_IMPORT_RE)) {
      queue.push(resolveRef(distDir, file, match[1]));
    }
  }
  return seen;
}

// Tamaño de una entrada en modo Vite multipage: su HTML + lo alcanzable desde él.
function entryGraphFiles(distDir, htmlFile) {
  const html = readFileSync(htmlFile, 'utf8');
  const refs = [];
  for (const m of html.matchAll(/(?:\bsrc|\bhref)\s*=\s*["']([^"']+)["']/gi)) {
    const ref = m[1];
    if (/^(https?:)?\/\//i.test(ref) || ref.startsWith('data:')) continue;
    refs.push(resolveRef(distDir, htmlFile, ref));
  }
  const files = new Set();
  for (const ref of refs) {
    for (const file of reachableFrom(distDir, ref)) files.add(file);
  }
  files.add(htmlFile);
  return files;
}

function fmtKiB(bytes) {
  return (bytes / 1024).toFixed(1);
}

const args = parseArgs(process.argv.slice(2));
const distDir = resolve(args.dist);

if (!existsSync(distDir)) {
  console.error(
    `::error::No existe el directorio de salida "${args.dist}". ¿Corrió el build del frontend? ` +
      'Si el proyecto usa otro outDir de Vite, ajustar el paso en .github/workflows/ci.yml.',
  );
  process.exit(1);
}

let budgets = null;
if (existsSync(args.budgets)) {
  try {
    budgets = JSON.parse(readFileSync(args.budgets, 'utf8'));
  } catch (err) {
    console.error(`::error::Presupuestos inválidos en ${args.budgets}: ${err.message}`);
    process.exit(2);
  }
} else {
  console.log(
    '::notice::Sin archivo de presupuestos: se informa el tamaño sin bloquear. PERF-02 se activa cuando ' +
      'los presupuestos acordados con PERF-01 se registren en .github/workflows/bundle-budgets.json ' +
      '(ver Docs/LOCAL_MEASUREMENT_PHASE_0.md).',
  );
}

const reachSets = new Map(); // entrada -> Set de archivos que carga
const owners = new Map(); // archivo -> cantidad de entradas que lo cargan
for (const entry of args.entries) {
  const entryDir = join(distDir, entry);
  let files = null;
  let mode = null;
  if (existsSync(entryDir) && statSync(entryDir).isDirectory()) {
    mode = 'directorio';
    files = new Set([entryDir]);
  } else if (existsSync(join(distDir, `${entry}.html`))) {
    mode = 'vite-multipage';
    files = entryGraphFiles(distDir, join(distDir, `${entry}.html`));
  } else {
    console.log(
      `::notice::Entrada "${entry}" no encontrada en el build (ni <dist>/${entry}/ ni <dist>/${entry}.html). ¿Está configurada en vite.config.ts (rollupOptions.input)?`,
    );
    reachSets.set(entry, null);
    continue;
  }
  reachSets.set(entry, { mode, files });
  for (const file of files) {
    owners.set(file, (owners.get(file) ?? 0) + 1);
  }
}

// En modo directorio el valor es directo; en modo grafo se suma archivo por archivo.
function entrySize(record) {
  if (record.mode === 'directorio') return dirSize(record.files.values().next().value);
  let total = 0;
  for (const file of record.files) {
    if (isCounted(file)) total += fileSize(file);
  }
  return total;
}

let failed = false;
const rows = [];
for (const entry of args.entries) {
  const record = reachSets.get(entry);
  if (record == null) {
    rows.push({ entry, size: null, note: 'entrada no encontrada en el build' });
    continue;
  }
  const size = entrySize(record);
  let note = record.mode === 'vite-multipage' ? 'informe (incluye chunks compartidos que carga la ventana)' : 'informe (sin presupuesto)';
  const budgetKiB = budgets && typeof budgets[entry] === 'number' ? budgets[entry] : null;
  if (budgetKiB != null) {
    const limitBytes = budgetKiB * 1024 * (1 + BUDGET_OVERRUN_TOLERANCE);
    if (size > limitBytes) {
      note = `SUPERA presupuesto+5 % (presupuesto ${budgetKiB} KiB)`;
      failed = true;
    } else if (size > budgetKiB * 1024) {
      note = `supera presupuesto (${budgetKiB} KiB); dentro de la tolerancia +5 %`;
    } else {
      note = `dentro de presupuesto (${budgetKiB} KiB)`;
    }
  }
  rows.push({ entry, size, note });
}

const totalSize = dirSize(distDir);
let sharedSize = 0;
for (const [file, count] of owners) {
  if (count > 1 && isCounted(file) && !file.endsWith(sep)) sharedSize += fileSize(file);
}

const lines = [];
lines.push('## Tamaño de bundle por ventana (PERF-02, fase 0)');
lines.push('');
lines.push('Por ventana: su HTML más los archivos que carga al abrirse (script, modulepreload, stylesheet, imports estáticos). Los chunks compartidos cuentan en cada ventana que los carga y una sola vez en el total.');
lines.push('');
lines.push('| Entrada | KiB | Estado |');
lines.push('|---|---|---|');
for (const r of rows) {
  lines.push(`| ${r.entry} | ${r.size == null ? '—' : fmtKiB(r.size)} | ${r.note} |`);
}
if (sharedSize > 0) {
  lines.push(`| ↳ chunks compartidos entre ventanas | ${fmtKiB(sharedSize)} | informativo |`);
}
lines.push(`| **total del build** | **${fmtKiB(totalSize)}** | informativo |`);
if (budgets == null) {
  lines.push('');
  lines.push(
    'Presupuestos no configurados: crear `.github/workflows/bundle-budgets.json` con ' +
      '`{ "avatar": <KiB>, "panel": <KiB> }` una vez acordados con datos de PERF-01. ' +
      'El control bloquea al superar presupuesto + 5 %.',
  );
}
const report = lines.join('\n');
console.log(report);
if (process.env.GITHUB_STEP_SUMMARY) {
  appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${report}\n`);
}

process.exit(failed ? 1 : 0);
