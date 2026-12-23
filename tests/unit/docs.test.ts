// Los documentos del repo no se contradicen con el árbol: enlaces y anclas que existen,
// rutas `Docs/…` citadas desde el código, diagramas que se pueden dibujar, tablas del DER y manuales con las mismas secciones.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, normalize } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import mermaid from 'mermaid';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');

/** Archivos del repo que calzan con `patterns`, con los nuevos y sin los borrados ni las skills de terceros. */
function files(...patterns: string[]): string[] {
  return execFileSync('git', ['ls-files', '-z', '-co', '--exclude-standard', '--', ...patterns], {
    cwd: ROOT,
    encoding: 'utf8',
  })
    .split('\0')
    .filter((file) => file && !file.startsWith('.agents/') && existsSync(join(ROOT, file)));
}

const read = (file: string) => readFileSync(join(ROOT, file), 'utf8').replace(/\r\n/g, '\n');

/** Quita los bloques de código cercados: ahí un corchete no es un enlace ni un `#` un título. */
const withoutFences = (text: string) => text.replace(/^( *)(`{3,}|~{3,})[^\n]*\n[\s\S]*?^ *\2`* *$/gm, '');

/** Anclas que GitHub genera para los títulos de un Markdown, con sufijo `-1`, `-2`… si se repiten. */
function anchors(text: string): Set<string> {
  const seen = new Map<string, number>();
  const result = new Set<string>();
  for (const [, title] of withoutFences(text).matchAll(/^#{1,6} +(.+?) *#*$/gm)) {
    const slug = title
      .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
      .toLowerCase()
      .replace(/[^\p{L}\p{M}\p{N}\p{Pc}\- ]/gu, '')
      .replace(/ /g, '-');
    const times = seen.get(slug) ?? 0;
    seen.set(slug, times + 1);
    result.add(times ? `${slug}-${times}` : slug);
  }
  return result;
}

/** Destinos de los enlaces e imágenes de un Markdown, sin los que están dentro de código. */
const links = (text: string) =>
  [...withoutFences(text).replace(/`[^`\n]*`/g, '').matchAll(/\]\(<?([^)\s>]+)>?(?: "[^"]*")?\)/g)].map(
    (match) => match[1],
  );

test('las anclas siguen las reglas de GitHub', () => {
  const found = anchors('# Voz: dictar, y más\n## `ask_user` (uno)\n## Igual\n## Igual\n```\n# no\n```\n');
  assert.deepEqual([...found], ['voz-dictar-y-más', 'ask_user-uno', 'igual', 'igual-1']);
  assert.deepEqual(links('[a](x.md#b) `[c](d)` ![e](f.png)\n```\n[g](h)\n```\n'), ['x.md#b', 'f.png']);
});

test('ningún enlace relativo ni ancla está roto', () => {
  const broken: string[] = [];
  for (const file of files('*.md', ':!.github/ISSUE_TEMPLATE')) {
    // Las plantillas quedan afuera: sus enlaces parten de la URL del issue.
    for (const link of links(read(file))) {
      if (/^[a-z][a-z+.-]*:/i.test(link)) continue;
      const [path, anchor] = decodeURIComponent(link).split('#');
      const target = path ? normalize(join(dirname(file), path)) : file;
      if (!existsSync(join(ROOT, target))) broken.push(`${file}: ${link} (no existe)`);
      else if (anchor && target.endsWith('.md') && !anchors(read(target)).has(anchor))
        broken.push(`${file}: ${link} (sin esa ancla)`);
    }
  }
  assert.deepEqual(broken, []);
});

test('los documentos citados desde el código existen', () => {
  const missing: string[] = [];
  for (const file of files('*.rs', '*.ts', '*.svelte', '*.mjs', '*.py', '*.ps1', '*.yml', '*.toml'))
    for (const [path] of read(file).matchAll(/\bDocs\/[\w./-]+\.md\b/g))
      if (!existsSync(join(ROOT, path))) missing.push(`${file}: ${path}`);
  assert.deepEqual(missing, []);
});

test('todos los diagramas Mermaid tienen sintaxis válida', async () => {
  const invalid: string[] = [];
  for (const file of files('*.md'))
    for (const [, code] of read(file).matchAll(/^```mermaid\n([\s\S]*?)^```$/gm))
      await mermaid.parse(code).catch((error) => invalid.push(`${file}: ${String(error).slice(0, 200)}`));
  assert.deepEqual(invalid, []);
});

test('el DER nombra todas las tablas y ninguna borrada', () => {
  const tables = new Set<string>();
  for (const file of files('crates/boetos-tasks/migrations/*.sql').sort())
    for (const [, verb, name, renamed] of read(file)
      .replace(/--.*$/gm, '')
      .matchAll(/\b(CREATE|DROP|ALTER) TABLE (?:IF (?:NOT )?EXISTS )?(\w+)(?: RENAME TO (\w+))?/gi)) {
      if (verb.toUpperCase() === 'CREATE') tables.add(name);
      else if (verb.toUpperCase() === 'DROP') tables.delete(name);
      else if (renamed) {
        tables.delete(name);
        tables.add(renamed);
      }
    }
  const drawn = new Set([...read('Docs/DER.md').matchAll(/^ {4}([A-Z_]+) \{$/gm)].map((match) => match[1].toLowerCase()));
  assert.ok(tables.size > 20, 'se leyeron las migraciones');
  assert.deepEqual([...drawn].sort(), [...tables].sort());
});

test('los dos manuales tienen las mismas secciones', () => {
  const shape = (file: string) =>
    [...withoutFences(read(file)).matchAll(/^(#{2,3}) (\d+\.)?/gm)].map((match) => `${match[1]} ${match[2] ?? ''}`);
  assert.deepEqual(shape('Docs/manual/USER_MANUAL_EN.md'), shape('Docs/manual/MANUAL_USUARIO_ES.md'));
});
