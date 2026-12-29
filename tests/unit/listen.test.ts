// Escucha del panel (TK #189): el micrófono no queda abierto si se suelta mientras abre.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Listener, type ListenHooks } from '../../src/panel/listen.svelte.ts';

/** Micrófono falso: cada apertura queda pendiente hasta que la prueba la concede con `grant`. */
function microphone() {
  const pending: (() => void)[] = [];
  const tracks: { live: boolean }[] = [];
  const getUserMedia = () => new Promise((resolve) => {
    pending.push(() => {
      const state = { live: true };
      tracks.push(state);
      const track = { stop: () => { state.live = false; }, addEventListener() {} };
      resolve({ getTracks: () => [track], getAudioTracks: () => [track] });
    });
  });
  Object.defineProperty(globalThis, 'navigator', { configurable: true, value: { mediaDevices: { getUserMedia } } });
  // Silencio: el volumen queda en cero, así que nunca se detecta voz.
  Object.assign(globalThis, {
    AudioContext: class {
      createAnalyser() { return { fftSize: 0, getFloatTimeDomainData() {} }; }
      createMediaStreamSource() { return { connect() {} }; }
      async close() {}
    },
    MediaRecorder: class { state = 'inactive'; start() {} stop() {} },
  });
  return {
    /** Concede la apertura más vieja y deja que la escucha reaccione. */
    async grant() {
      pending.shift()!();
      await new Promise((resolve) => setImmediate(resolve));
    },
    open: () => tracks.filter((track) => track.live).length,
  };
}

function panel() {
  const sent: string[] = [];
  const hooks: ListenHooks = {
    begin() {}, text() {}, send: (value) => sent.push(value), error() {},
    busy: () => false, engine: () => 'whisper', language: () => 'es-AR',
  };
  return { hooks, sent };
}

test('soltar mientras se abre el micrófono lo cierra y no envía nada', async () => {
  const mic = microphone();
  const { hooks, sent } = panel();
  const listener = new Listener();
  const dictating = listener.dictate(hooks);
  await listener.finishAndSend();
  await mic.grant();
  await dictating;
  assert.equal(listener.mode, 'off');
  assert.equal(mic.open(), 0);
  assert.deepEqual(sent, []);
});

test('volver a apretar antes de que abra dicta como si no se hubiera soltado', async () => {
  const mic = microphone();
  const { hooks } = panel();
  const listener = new Listener();
  const first = listener.dictate(hooks);
  await listener.finishAndSend();
  const second = listener.dictate(hooks);
  await mic.grant();
  await Promise.all([first, second]);
  assert.equal(listener.mode, 'dictate');
  assert.equal(mic.open(), 1);
  listener.stop();
});

test('un dictado suelto sin voz se cierra solo', async (t) => {
  t.mock.timers.enable({ apis: ['Date', 'setInterval'] });
  const mic = microphone();
  const { hooks, sent } = panel();
  const listener = new Listener();
  const dictating = listener.dictate(hooks);
  await mic.grant();
  await dictating;
  t.mock.timers.tick(11_000);
  assert.equal(listener.mode, 'dictate');
  t.mock.timers.tick(2_000);
  assert.equal(listener.mode, 'off');
  assert.equal(mic.open(), 0);
  assert.deepEqual(sent, []);
});
