// Genera los avisos de licencia de lo que viaja dentro del instalador de Windows o del APK: los
// crates que enlaza la app, las dependencias npm de producción y, en el APK, las bibliotecas de
// Android. Lo llaman scripts/build-installer.ps1 y scripts/build-apk.ps1.
//
// Uso: node scripts/third-party-licenses.mjs <archivo de salida> [windows|android]
// Sale con 1 si un paquete no trae el texto de su licencia ni hay uno estándar para reemplazarlo.
import { execFileSync } from 'node:child_process';
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
/** Qué se empaqueta en cada plataforma: carpeta npm, carpeta del crate, su nombre y el destino de Rust. */
const APPS = {
  windows: { npm: ROOT, cargo: ROOT, crate: 'boetos', target: 'x86_64-pc-windows-msvc' },
  android: { npm: join(ROOT, 'mobile'), cargo: join(ROOT, 'mobile', 'src-tauri'), crate: 'boetos-mobile', target: 'aarch64-linux-android' },
};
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

/** Crates que la app enlaza en su plataforma: sigue las dependencias normales, sin las de build ni de pruebas. */
function crates({ cargo, crate, target }) {
  const args = ['metadata', '--format-version', '1', '--locked', '--filter-platform', target];
  const meta = JSON.parse(execFileSync('cargo', args, { cwd: cargo, encoding: 'utf8', maxBuffer: 1 << 28 }));
  const packages = new Map(meta.packages.map((item) => [item.id, item]));
  const nodes = new Map(meta.resolve.nodes.map((node) => [node.id, node]));
  const pending = [meta.packages.find((item) => item.name === crate && !item.source).id];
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
function npmPackages({ npm }) {
  const lock = JSON.parse(readFileSync(join(npm, 'package-lock.json'), 'utf8'));
  return Object.entries(lock.packages).filter(([path, item]) => path && !item.dev && !item.devOptional && !item.optional).map(([path]) => {
    const manifest = JSON.parse(readFileSync(join(npm, path, 'package.json'), 'utf8'));
    const repository = manifest.repository?.url ?? manifest.repository;
    return {
      name: manifest.name,
      version: manifest.version,
      license: typeof manifest.license === 'string' ? manifest.license : '',
      url: typeof repository === 'string' ? repository : `https://www.npmjs.com/package/${manifest.name}`,
      authors: [manifest.author?.name ?? manifest.author].filter((name) => typeof name === 'string'),
      folder: join(npm, path),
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
  // Apache-2.0 no depende del titular si el texto deja el apndice sin completar.
  if (item.license === 'Apache-2.0')
    return all.flatMap((other) => other.texts).find((text) => text.includes('[yyyy] [name of copyright owner]') && text.includes('END OF TERMS')) ?? null;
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
  if (!output || output.startsWith('-')) throw new Error('Falta el archivo de salida.');
  const platform = process.argv[3] ?? 'windows';
  const app = APPS[platform];
  if (!app) throw new Error(`Plataforma desconocida: ${platform}.`);
  const mit = readFileSync(join(ROOT, 'LICENSE'), 'utf8').replace(/\r\n/g, '\n').trim();
  const extra = (file) => [readFileSync(join(ROOT, 'scripts', 'licenses', file), 'utf8').replace(/\r\n/g, '\n').trim()];
  const all = [...crates(app), ...npmPackages(app)].map((item) => ({ ...item, texts: licenseTexts(item.folder) }));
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
    { name: 'Rust standard library', version: '', license: 'MIT OR Apache-2.0', url: 'https://github.com/rust-lang/rust', texts: [mit.replace(/^Copyright .*$/m, 'Copyright (c) The Rust Project Contributors')] },
  );
  if (platform === 'windows') {
    all.push({ name: 'WebView2 Loader', version: '', license: 'BSD-3-Clause', url: 'https://www.nuget.org/packages/Microsoft.Web.WebView2', texts: extra('webview2.txt') });
    const apache = all.flatMap(({ texts }) => texts).find((text) => /^\s*Apache License\s+Version 2\.0/.test(text) && text.includes('END OF TERMS'));
    if (!apache) throw new Error('No se encontró el texto de Apache-2.0 para el modelo opcional.');
    all.push({ name: 'static-similarity-mrl-multilingual-v1-d256-int8 (descarga opcional)', version: 'f26a61fa26aea89f18126eb7653e827ecda9b86a',
      license: 'Apache-2.0', url: 'https://huggingface.co/taskyon/static-similarity-mrl-multilingual-v1-d256-int8', texts: [apache] });
  } else {
    // Bibliotecas que agrega Gradle: no están en Cargo.lock ni en package-lock.json.
    const apache = all.flatMap(({ texts }) => texts).find((text) => /^\s*Apache License\s+Version 2\.0/.test(text) && text.includes('END OF TERMS'));
    if (!apache) throw new Error('No se encontró el texto de Apache-2.0.');
    for (const [name, url] of [
      ['AndroidX, CameraX y Material Components', 'https://github.com/androidx/androidx https://github.com/material-components/material-components-android'],
      ['Kotlin y kotlinx (coroutines, serialization)', 'https://github.com/JetBrains/kotlin https://github.com/Kotlin'],
      ['Jackson (annotations, core, databind, datatype-json-org)', 'https://github.com/FasterXML'],
      ['Firebase components y encoders, Google DataTransport', 'https://github.com/firebase/firebase-android-sdk'],
      ['Guava ListenableFuture, Error Prone y AutoValue annotations, javax.inject, JSpecify', 'https://github.com/google'],
    ]) all.push({ name, version: '', license: 'Apache-2.0', url, texts: [apache] });
    all.push({
      name: 'ML Kit y Google Play services', version: '', license: 'condiciones de Google', url: 'https://developers.google.com/ml-kit/terms',
      texts: ['Bibliotecas de Google para leer el codigo QR. Se usan segun https://developers.google.com/ml-kit/terms y https://developers.google.com/terms\nGoogle libraries used to scan the QR code, under the terms at the addresses above.'],
    });
  }
  all.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  const text = render(all);
  mkdirSync(dirname(resolve(output)), { recursive: true });
  writeFileSync(output, text);
  console.log(`${all.length} componentes, ${(text.length / 1024).toFixed(0)} KiB: ${output}`);
}
