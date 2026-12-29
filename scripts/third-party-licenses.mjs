// Genera los avisos de licencia de lo que viaja dentro del instalador de Windows: los crates que
// enlaza `boetos` y las dependencias npm de producción. Lo llama scripts/build-installer.ps1.
//
// Uso: node scripts/third-party-licenses.mjs <archivo de salida>
// Sale con 1 si un paquete no trae el texto de su licencia ni hay uno estándar para reemplazarlo.
import { execFileSync } from 'node:child_process';
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const TARGET = 'x86_64-pc-windows-msvc';
const LICENSE_FILE = /^(licen[cs]es?|copying|notice|copyright|unlicense)([.\-_].*)?$/i;

/** Textos de licencia de la carpeta de un paquete, en orden estable; vacío si no trae ninguno. */
export function licenseTexts(folder) {
  const found = [];
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    if (!LICENSE_FILE.test(entry.name) || /\.(rs|js|ts|json|html)$/i.test(entry.name)) continue;
    const path = join(folder, entry.name);
    if (entry.isFile()) found.push(path);
    else if (entry.isDirectory())
      for (const file of readdirSync(path, { withFileTypes: true })) if (file.isFile()) found.push(join(path, file.name));
  }
  return found.sort().map((path) => readFileSync(path, 'utf8').replace(/\r\n/g, '\n').trim()).filter(Boolean);
}

/** Crates que `boetos` enlaza en Windows: sigue las dependencias normales, sin las de build ni de pruebas. */
function crates() {
  const args = ['metadata', '--format-version', '1', '--locked', '--filter-platform', TARGET];
  const meta = JSON.parse(execFileSync('cargo', args, { cwd: ROOT, encoding: 'utf8', maxBuffer: 1 << 28 }));
  const packages = new Map(meta.packages.map((item) => [item.id, item]));
  const nodes = new Map(meta.resolve.nodes.map((node) => [node.id, node]));
  const pending = [meta.packages.find((item) => item.name === 'boetos' && !item.source).id];
  const seen = new Set(pending);
  while (pending.length)
    for (const dep of nodes.get(pending.pop()).deps)
      if (!seen.has(dep.pkg) && dep.dep_kinds.some(({ kind }) => kind === null)) {
        seen.add(dep.pkg);
        pending.push(dep.pkg);
      }
  return [...seen].map((id) => packages.get(id)).filter((item) => item.source).map((item) => ({
    name: item.name,
    version: item.version,
    license: item.license ?? '',
    url: item.repository ?? `https://crates.io/crates/${item.name}`,
    authors: item.authors,
    folder: dirname(item.manifest_path),
  }));
}

/** Dependencias npm de producción instaladas, según el lock. */
function npmPackages() {
  const lock = JSON.parse(readFileSync(join(ROOT, 'package-lock.json'), 'utf8'));
  return Object.entries(lock.packages).filter(([path, item]) => path && !item.dev && !item.devOptional && !item.optional).map(([path]) => {
    const manifest = JSON.parse(readFileSync(join(ROOT, path, 'package.json'), 'utf8'));
    const repository = manifest.repository?.url ?? manifest.repository;
    return {
      name: manifest.name,
      version: manifest.version,
      license: typeof manifest.license === 'string' ? manifest.license : '',
      url: typeof repository === 'string' ? repository : `https://www.npmjs.com/package/${manifest.name}`,
      authors: [manifest.author?.name ?? manifest.author].filter((name) => typeof name === 'string'),
      folder: join(ROOT, path),
    };
  });
}

/**
 * Texto para un paquete que declara su licencia pero no la trae: el de otro paquete del mismo
 * repositorio, o el estándar si no depende del titular. Devuelve `null` si no hay ninguno válido.
 */
export function fallbackText(item, all, mit) {
  const sibling = all.find((other) => other.url === item.url && other.license === item.license && other.texts.length);
  if (sibling) return sibling.texts[0];
  if (item.license === 'MIT' || item.license === 'MIT OR Apache-2.0') {
    const holder = item.authors.map((author) => author.replace(/ *<[^>]*>/, '')).join(', ') || `the ${item.name} authors`;
    return mit.replace(/^Copyright .*$/m, () => `Copyright (c) ${holder}`);
  }
  if (!['MPL-2.0', 'BSL-1.0'].includes(item.license)) return null;
  return all.find((other) => other.license === item.license && other.texts.length)?.texts[0] ?? null;
}

/** Documento final: cada texto aparece una vez, precedido por los paquetes que lo usan. */
export function render(items) {
  const groups = new Map();
  for (const item of items)
    for (const text of item.texts) groups.set(text, [...(groups.get(text) ?? []), item]);
  const line = '='.repeat(80);
  const sections = [...groups].map(([text, users]) =>
    [line, ...users.map(({ name, version, license, url }) => `${name} ${version} (${license}) ${url}`), line, '', text, ''].join('\n'));
  return [
    'Boetos incluye software de terceros. / Boetos includes third-party software.',
    '',
    'Cada aviso va precedido por los componentes a los que se aplica. El codigo fuente de cada uno esta en la direccion indicada; se usan sin modificar.',
    'Each notice is preceded by the components it applies to. Their source code is available at the listed address; they are used unmodified.',
    '',
    ...sections,
  ].join('\n');
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const output = process.argv[2];
  if (!output) throw new Error('Falta el archivo de salida.');
  const mit = readFileSync(join(ROOT, 'LICENSE'), 'utf8').replace(/\r\n/g, '\n').trim();
  const extra = (file) => [readFileSync(join(ROOT, 'scripts', 'licenses', file), 'utf8').replace(/\r\n/g, '\n').trim()];
  const all = [...crates(), ...npmPackages()].map((item) => ({ ...item, texts: licenseTexts(item.folder) }));
  const missing = [];
  for (const item of all.filter(({ texts }) => !texts.length)) {
    const text = fallbackText(item, all, mit);
    if (text) item.texts = [text];
    else missing.push(`${item.name} ${item.version} (${item.license || 'sin licencia declarada'})`);
  }
  if (missing.length) {
    console.error(`Sin texto de licencia: ${missing.join(', ')}`);
    process.exit(1);
  }
  // Lo que viaja en la app sin figurar como paquete.
  all.push(
    { name: 'Lucide', version: '(iconos)', license: 'ISC', url: 'https://github.com/lucide-icons/lucide', texts: extra('lucide.txt') },
    { name: 'WebView2 Loader', version: '', license: 'BSD-3-Clause', url: 'https://www.nuget.org/packages/Microsoft.Web.WebView2', texts: extra('webview2.txt') },
    { name: 'Rust standard library', version: '', license: 'MIT OR Apache-2.0', url: 'https://github.com/rust-lang/rust', texts: [mit.replace(/^Copyright .*$/m, 'Copyright (c) The Rust Project Contributors')] },
  );
  all.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  const text = render(all);
  mkdirSync(dirname(resolve(output)), { recursive: true });
  writeFileSync(output, text);
  console.log(`${all.length} componentes, ${(text.length / 1024).toFixed(0)} KiB: ${output}`);
}
