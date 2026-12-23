// El release solo sale si el tag es la versión que declaran todos los archivos del repo.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT = join(ROOT, '.github', 'workflows', 'scripts', 'check-release-tag.mjs');
const { version } = JSON.parse(readFileSync(join(ROOT, 'package.json'), 'utf8')) as { version: string };

const run = (...args: string[]) => spawnSync(process.execPath, [SCRIPT, ...args], { encoding: 'utf8' });

test('todos los archivos declaran la misma versión', () => {
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), version);
});

test('acepta solo el tag de esa versión', () => {
  assert.equal(run(`v${version}`).status, 0);
  for (const tag of [version, `v${version}-beta`, 'v0.0.0']) {
    const result = run(tag);
    assert.equal(result.status, 1, tag);
    assert.match(result.stderr, /se esperaba/);
  }
});
