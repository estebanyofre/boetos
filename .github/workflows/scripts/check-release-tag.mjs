// Comprueba que todos los archivos que declaran la versión de Boetos coincidan y, si se
// pasa un tag, que sea exactamente `v<versión>`. Evita publicar un release cuyo instalador
// lleva otra versión (el nombre y la versión del MSI salen de tauri.conf.json).
//
// Uso: node check-release-tag.mjs [vX.Y.Z]   (desde cualquier carpeta)
// Sale con 0 e imprime la versión, o con 1 y el motivo en stderr.
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const read = (file) => readFileSync(join(ROOT, file), 'utf8');

const versions = {
  'package.json': JSON.parse(read('package.json')).version,
  'package-lock.json': JSON.parse(read('package-lock.json')).version,
  'src-tauri/tauri.conf.json': JSON.parse(read('src-tauri/tauri.conf.json')).version,
  // El `version` de la sección [package]; los de las dependencias no empiezan la línea.
  'src-tauri/Cargo.toml': read('src-tauri/Cargo.toml').match(/^version\s*=\s*"([^"]+)"/m)?.[1],
};

/** Corta con código 1 y deja el motivo como anotación visible en GitHub Actions. */
function fail(message) {
  console.error(`::error::${message}`);
  process.exit(1);
}

const version = versions['src-tauri/tauri.conf.json'];
const listed = Object.entries(versions)
  .map(([file, value]) => `${file}: ${value}`)
  .join(', ');

if (Object.values(versions).some((value) => value !== version)) {
  fail(`Las versiones no coinciden (${listed}).`);
}
// Windows Installer solo acepta versiones numéricas: un sufijo como -beta rompería el MSI.
if (!/^\d+\.\d+\.\d+$/.test(version ?? '')) fail(`La versión «${version}» no es X.Y.Z.`);

const tag = process.argv[2];
if (tag && tag !== `v${version}`) {
  fail(`El tag «${tag}» no corresponde a la versión del código: se esperaba «v${version}».`);
}

console.log(version);
