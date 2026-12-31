import assert from 'node:assert/strict';
import { test } from 'node:test';
import { acceleratorFrom, shortcutLabel } from '../../src/panel/shortcuts.svelte.ts';

const key = (code: string, name: string, mods: Partial<KeyboardEvent> = {}) =>
  ({ code, key: name, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods });

test('la combinación sale de la tecla física y sus modificadores', () => {
  assert.equal(acceleratorFrom(key('KeyB', 'b', { ctrlKey: true, altKey: true })), 'Control+Alt+KeyB');
  assert.equal(acceleratorFrom(key('Digit2', '@', { shiftKey: true, metaKey: true })), 'Shift+Super+Digit2');
  assert.equal(acceleratorFrom(key('F8', 'F8')), 'F8');
  assert.equal(acceleratorFrom(key('ControlLeft', 'Control', { ctrlKey: true })), undefined);
  assert.equal(acceleratorFrom(key('AltRight', 'AltGraph', { altKey: true })), undefined);
});

test('el atajo se lee con los nombres de cada sistema', () => {
  assert.equal(shortcutLabel('CommandOrControl+Shift+Space', false), 'Ctrl+Mayús+Espacio');
  assert.equal(shortcutLabel('CommandOrControl+Shift+M', true), '⌘+Mayús+M');
  assert.equal(shortcutLabel('Control+Super+KeyK', false), 'Ctrl+Win+K');
  assert.equal(shortcutLabel('', false), 'Sin asignar');
});
