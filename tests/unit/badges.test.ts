// Las insignias fijas del README coinciden con el repo y las demás apuntan a este proyecto.
import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const badges = [
  ...readFileSync(join(ROOT, 'README.md'), 'utf8').matchAll(/\[!\[[^\]]+\]\((https:\/\/img\.shields\.io\/[^)]+)\)\]\(([^)]+)\)/g),
].map(([, image, target]) => ({ image, target }));

test('la insignia de personajes cuenta los temas integrados', () => {
  const themes = join(ROOT, 'src-tauri', 'themes');
  const total = readdirSync(themes).filter((name) => existsSync(join(themes, name, 'theme.json'))).length;
  assert.ok(badges.some(({ image }) => image.includes(`/badge/personajes-${total}-`)), `hay ${total} personajes`);
});

test('las insignias dinámicas leen este repositorio y workflows que existen', () => {
  const dynamic = badges.filter(({ image }) => !image.includes('/badge/'));
  assert.ok(dynamic.length > 0, 'se leyeron las insignias');
  for (const { image, target } of dynamic) {
    assert.ok(image.includes('/estebanyofre/boetos'), image);
    assert.ok(target.includes('/estebanyofre/boetos'), target);
    const workflow = /\/workflow\/status\/estebanyofre\/boetos\/([\w.-]+)/.exec(image)?.[1];
    if (workflow) assert.ok(existsSync(join(ROOT, '.github', 'workflows', workflow)), workflow);
  }
});
