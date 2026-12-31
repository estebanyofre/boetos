import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

test('el código fuente no contiene el carácter de reemplazo de Unicode', () => {
  // Solo fuentes: las migraciones de SQLite ya publicadas son inmutables.
  const crates = readdirSync('crates', { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map(({ name }) => join('crates', name, 'src'));
  const roots = ['src', 'src-tauri/src', 'mobile/src', 'mobile/src-tauri/src', ...crates];
  const damaged: string[] = [];
  for (const root of roots) {
    for (const entry of readdirSync(root, { recursive: true, withFileTypes: true })) {
      if (!entry.isFile() || !/\.(?:rs|[cm]?js|ts|svelte|css|html|json|svg)$/.test(entry.name)) continue;
      const path = join(entry.parentPath, entry.name);
      const lines = readFileSync(path, 'utf8').split('\n');
      for (const [index, line] of lines.entries()) {
        if (line.includes('\uFFFD')) damaged.push(`${path}:${index + 1}`);
      }
    }
  }
  assert.deepEqual(damaged.sort(), []);
});
