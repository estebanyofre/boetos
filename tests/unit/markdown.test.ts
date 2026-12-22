// Unitarios del Markdown del chat (TK #77): `node --test tests/unit/`.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { decodeEntities, isClosedFence, parseMarkdown, type Tokens } from '../../src/shared/markdown.ts';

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
