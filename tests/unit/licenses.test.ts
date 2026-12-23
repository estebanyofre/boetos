// La licencia declarada en cada paquete coincide con LICENSE y toda skill copiada tiene su aviso.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const read = (...path: string[]) => readFileSync(join(ROOT, ...path), 'utf8');

test('todos los paquetes declaran la licencia MIT', () => {
  assert.match(read('LICENSE'), /^MIT License\r?\n/);
  assert.equal(JSON.parse(read('package.json')).license, 'MIT');
  assert.equal(JSON.parse(read('package-lock.json')).packages[''].license, 'MIT');
  assert.match(read('Cargo.toml'), /^license = "MIT"$/m);
  const crates = readdirSync(join(ROOT, 'crates')).map((name) => join('crates', name));
  for (const folder of ['src-tauri', ...crates])
    assert.match(read(folder, 'Cargo.toml'), /^license\.workspace = true$/m, folder);
});

test('cada skill de terceros figura en los avisos', () => {
  const skills = Object.entries<{ source: string }>(JSON.parse(read('skills-lock.json')).skills);
  const rows = read('THIRD_PARTY_NOTICES.md').split('\n').filter((line) => line.startsWith('| `'));
  const missing = skills
    .filter(([name, { source }]) => !rows.some((row) => row.includes(`\`${name}\``) && row.includes(`[${source}]`)))
    .map(([name]) => name);
  assert.ok(skills.length > 0, 'se leyó skills-lock.json');
  assert.deepEqual(missing, []);
});
