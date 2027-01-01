import { test } from 'node:test';
import assert from 'node:assert/strict';
import { formMessage, parseWidget, widgetText, LIMITS } from '../../src/shared/widgets.ts';
import { splitBlocks, blocksAsText } from '../../src/shared/questions.ts';

const chart = { type: 'bar', title: 'Planes', labels: ['A', 'B'], series: [{ name: 'precio', values: [10, 20] }] };
const parse = (value: unknown) => parseWidget(JSON.stringify(value));

test('un gráfico y una tabla válidos se leen y tienen alternativa en texto', () => {
  assert.equal(widgetText(parse(chart)!), 'Planes\nprecio: A 10, B 20');
  const table = { type: 'table', columns: ['x', 'y'], rows: [['a', 1]] };
  assert.equal(widgetText(parse(table)!), 'x | y\na | 1');
});

test('lo inválido, enorme o extremo se rechaza', () => {
  assert.equal(parseWidget('{no es json'), null);
  assert.equal(parseWidget('x'.repeat(LIMITS.json + 1)), null);
  assert.equal(parse({ ...chart, type: 'html' }), null);
  assert.equal(parse({ ...chart, series: [{ name: 'a', values: [1] }] }), null);
  assert.equal(parse({ ...chart, series: [{ name: 'a', values: [1, 1e300] }] }), null);
  assert.equal(parse({ type: 'pie', labels: ['a'], series: [{ values: [-1] }] }), null);
  assert.equal(parse({ type: 'table', columns: ['x'], rows: Array(LIMITS.rows + 1).fill([1]) }), null);
  assert.equal(parseWidget('{"type":"bar","labels":["a"],"series":[{"values":[null]}]}'), null);
});

test('el HTML en los textos queda como texto', () => {
  const widget = parse({ ...chart, title: '<img src=x onerror=alert(1)>' });
  assert.equal(widget?.title, '<img src=x onerror=alert(1)>');
});

test('un formulario arma el mensaje con sus valores', () => {
  assert.equal(formMessage('Cuota de {1} en {2} meses, {9}', ['1000', '12']), 'Cuota de 1000 en 12 meses, {9}');
});

test('el bloque se separa del mensaje y se exporta como texto', () => {
  const content = `Mirá:\n\`\`\`boetos-widget\n${JSON.stringify(chart)}\n\`\`\``;
  const [, block] = splitBlocks(content);
  assert.ok(typeof block !== 'string' && block.kind === 'widget' && block.widget);
  assert.match(blocksAsText(content), /precio: A 10, B 20/);
  const [broken] = splitBlocks('```boetos-widget\n{"type":"x"}\n```');
  assert.ok(typeof broken !== 'string' && broken.kind === 'widget' && broken.widget === null);
});
