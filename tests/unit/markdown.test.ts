// Unitarios del Markdown del chat (TK #77): `node --test tests/unit/`.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { decodeEntities, growingParser, isClosedFence, parseMarkdown, type Tokens } from '../../src/shared/markdown.ts';

test('reconoce tablas, listas anidadas y citas', () => {
  const [table, list, quote] = parseMarkdown('| a | b |\n|:--|--:|\n| 1 | 2 |\n\n- uno\n  - dos\n\n> cita')
    .filter((token) => token.type !== 'space');
  assert.equal(table.type, 'table');
  assert.deepEqual((table as Tokens.Table).align, ['left', 'right']);
  assert.ok((list as Tokens.List).items[0].tokens.some((token) => token.type === 'list'));
  assert.equal(quote.type, 'blockquote');
});

test('solo da por cerrado un bloque con su cierre', () => {
  assert.equal(isClosedFence('```mermaid\ngraph TD\n```\n'), true);
  assert.equal(isClosedFence('~~~~mermaid\ngraph TD\n~~~~'), true);
  assert.equal(isClosedFence('```mermaid\ngraph TD'), false);
  assert.equal(isClosedFence('```mermaid'), false);
  assert.equal(isClosedFence('````mermaid\n```'), false);
});

test('decodifica entidades y deja las desconocidas', () => {
  assert.equal(decodeEntities('a &amp; b &lt;x&gt; &#39; &#x41; &zzz; &#99999999;'), "a & b <x> ' A &zzz; &#99999999;");
});

/** Azar repetible: una falla se puede volver a correr. */
function random(seed: number) {
  return (limit: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return Math.floor((seed / 2147483648) * limit);
  };
}

test('una respuesta que crece da el mismo árbol que analizarla entera, con cualquier corte', () => {
  const pieces = ['Hola **mundo**', '\n', '\n\n', '# Título\n', '===\n', '---\n', '- uno\n', '  - dos\n', '2. otro\n', '- [x] hecho\n', '    sangría\n',
    '```js\n', 'const a = 1;\n', '```\n', '~~~\n', '> cita\n', '| a | b |\n', '|---|---|\n', '| 1 | 2 |\n', '<div>\n', '</div>\n', '<!-- nota\n',
    '[ref]: https://x.y\n', '[ref]', 'texto\tcon tab\n', '\tcódigo\n', 'fin de Windows\r\n', '`x', '*', '\\', ' ', '  \n', '1986. año\n', '- [ref]: https://z.w\n'];
  for (let seed = 1; seed <= 3000; seed += 1) {
    const pick = random(seed);
    const text = Array.from({ length: 4 + pick(22) }, () => pieces[pick(pieces.length)]).join('');
    const parse = growingParser();
    for (let end = 0; end < text.length;) {
      end = Math.min(text.length, end + 1 + pick(14));
      const source = text.slice(0, end);
      assert.deepEqual([...parse(source)], [...parseMarkdown(source)], `semilla ${seed}: ${JSON.stringify(source)}`);
    }
  }
});

test('los bloques cerrados son los mismos objetos y otro texto empieza de cero', () => {
  const parse = growingParser();
  const first = parse('# Título\n\nUno\n\n- a\n');
  const next = parse('# Título\n\nUno\n\n- a\n- b\n\nDos');
  assert.equal(next[0], first[0]);
  assert.ok(next.indexOf(first[1]) === 1);
  assert.equal((next.find((token) => token.type === 'list') as Tokens.List).items.length, 2);
  assert.deepEqual([...parse('Otra cosa')], [...parseMarkdown('Otra cosa')]);
});
