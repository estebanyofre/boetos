// Lectura por frases (TK #219): español e inglés, abreviaturas, números y bloques a medio llegar.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { speechSentences } from '../../src/panel/voice.svelte.ts';

test('corta por frases sin partir abreviaturas ni números', () => {
  assert.deepEqual(speechSentences('El Dr. Pérez cobra 3.500 pesos. ¿Vamos? Sí.', true), ['El Dr. Pérez cobra 3.500 pesos.', '¿Vamos?', 'Sí.']);
  assert.deepEqual(speechSentences('Mr. Smith paid 3.5 dollars. Done!', true), ['Mr. Smith paid 3.5 dollars.', 'Done!']);
});

test('mientras llega, no lee la frase a medias ni un bloque sin cerrar', () => {
  assert.deepEqual(speechSentences('Primera. Segunda sin termin', false), ['Primera.']);
  assert.deepEqual(speechSentences('Mirá esto. Va:\n```js\nconst a = 1. Dos. Tres', false), ['Mirá esto.']);
  assert.deepEqual(speechSentences('', false), []);
});
