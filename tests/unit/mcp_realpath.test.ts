// Lo que se precarga en un servidor MCP de Node aislado (crates/boetos-tasks/src/mcp/realpath.cjs).
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after, test } from 'node:test';

const require = createRequire(import.meta.url);
const fs = require('node:fs');

const base: string = fs.realpathSync.native(fs.mkdtempSync(join(tmpdir(), 'boetos-realpath-')));
const lstat = fs.lstatSync;
const fail = (code: string) => Object.assign(new Error(code), { code });
/** Rutas que el contenedor no puede leer. */
const closed = new Set([dirname(base)]);

// Como en Windows Server: la variante nativa se niega y las carpetas de arriba están cerradas.
fs.realpathSync.native = () => {
  throw fail('EPERM');
};
fs.realpath.native = (_path: string, _options: unknown, done: (error: Error) => void) => done(fail('EPERM'));
fs.lstatSync = (path: string) => {
  if (closed.has(path)) throw fail('EPERM');
  return lstat(path);
};
require('../../crates/boetos-tasks/src/mcp/realpath.cjs');

after(() => fs.rmSync(base, { recursive: true, force: true }));

test('si Windows niega la ruta final, se resuelve aunque lo de arriba esté cerrado', async () => {
  const folder = join(base, 'carpeta');
  fs.mkdirSync(folder);
  assert.equal(fs.realpathSync(folder), folder);
  assert.equal(await fs.promises.realpath(folder), folder);
  assert.equal(await new Promise((done) => fs.realpath(folder, (_: unknown, found: string) => done(found))), folder);
});

test('sigue los enlaces, también en medio de la ruta', () => {
  const target = join(base, 'destino');
  fs.mkdirSync(join(target, 'dentro'), { recursive: true });
  fs.symlinkSync(target, join(base, 'enlace'), 'junction');
  assert.equal(fs.realpathSync(join(base, 'enlace', 'dentro')), join(target, 'dentro'));
});

test('un destino cerrado o que no existe sigue siendo un error', async () => {
  const secret = join(base, 'secreto');
  closed.add(secret);
  assert.throws(() => fs.realpathSync(secret), { code: 'EPERM' });
  await assert.rejects(fs.promises.realpath(secret), { code: 'EPERM' });
  assert.throws(() => fs.realpathSync(join(base, 'falta')), { code: 'ENOENT' });
});
