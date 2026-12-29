// Avisos de terceros del instalador: ningún paquete queda sin texto y el empaquetado los incluye.
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fallbackText, licenseTexts, render } from '../../scripts/third-party-licenses.mjs';

const MIT = 'MIT License\n\nCopyright (c) 2026 Boetos\n\nPermiso';
const item = (name: string, license: string, texts: string[] = [], url = name, authors: string[] = []) => ({
  name, version: '1.0.0', license, url, authors, texts,
});

test('lee los textos de licencia de un paquete y no su código', () => {
  const folder = mkdtempSync(join(tmpdir(), 'boetos-lic-'));
  try {
    mkdirSync(join(folder, 'LICENSES'));
    writeFileSync(join(folder, 'LICENSE-MIT'), 'mit\r\n');
    writeFileSync(join(folder, 'LICENSES', 'BSD.txt'), 'bsd');
    writeFileSync(join(folder, 'license.rs'), 'fn main() {}');
    writeFileSync(join(folder, 'README.md'), 'leeme');
    assert.deepEqual(licenseTexts(folder).sort(), ['bsd', 'mit']);
  } finally {
    rmSync(folder, { recursive: true });
  }
});

test('sin texto propio usa el del mismo repositorio, el estándar, o ninguno', () => {
  const all = [item('a', 'BSD-3-Clause', ['bsd de a'], 'repo'), item('m', 'MPL-2.0', ['mpl'])];
  assert.equal(fallbackText(item('b', 'BSD-3-Clause', [], 'repo'), all, MIT), 'bsd de a');
  assert.equal(fallbackText(item('c', 'MPL-2.0'), all, MIT), 'mpl');
  assert.match(fallbackText(item('d', 'MIT', [], 'd', ['Ana <ana@example.com>']), all, MIT)!, /^Copyright \(c\) Ana$/m);
  // Una BSD ajena lleva el nombre de otro titular: no sirve de reemplazo.
  assert.equal(fallbackText(item('e', 'BSD-3-Clause'), all, MIT), null);
});

test('un texto compartido aparece una vez con todos sus paquetes', () => {
  const text = render([item('a', 'MIT', ['TEXTO']), item('b', 'MIT', ['TEXTO'])]);
  assert.equal(text.split('TEXTO').length, 2);
  assert.match(text, /^a 1\.0\.0 \(MIT\) a\nb 1\.0\.0 \(MIT\) b$/m);
});

test('el instalador genera los avisos y los incluye', () => {
  const root = new URL('../../', import.meta.url);
  const { bundle } = JSON.parse(readFileSync(new URL('src-tauri/tauri.bundle.conf.json', root), 'utf8'));
  assert.deepEqual(Object.values(bundle.resources).sort(), ['LICENSE.txt', 'THIRD_PARTY_LICENSES.txt']);
  const script = readFileSync(new URL('scripts/build-installer.ps1', root), 'utf8');
  assert.match(script, /third-party-licenses\.mjs src-tauri\/gen\/THIRD_PARTY_LICENSES\.txt/);
  assert.match(script, /--config src-tauri\/tauri\.bundle\.conf\.json/);
});

test('el APK genera los avisos, los incluye y no se publica con rutas personales', () => {
  const script = readFileSync(new URL('../../scripts/build-apk.ps1', import.meta.url), 'utf8');
  assert.match(script, /third-party-licenses\.mjs'\) \(Join-Path \$assets 'THIRD_PARTY_LICENSES\.txt'\) android/);
  assert.match(script, /GetEntry\("assets\/\$notice"\)/);
  assert.match(script, /--remap-path-prefix=\$HOME=home/);
});
