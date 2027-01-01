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

/** Analizador cuyo volumen decide la prueba, y reconocedor del host que graba de mentira. */
async function speaking() {
  const mic = microphone();
  let level = 0;
  let stopped = 0;
  Object.assign(globalThis, {
    AudioContext: class {
      createAnalyser() { return { fftSize: 4, getFloatTimeDomainData: (samples: Float32Array) => samples.fill(level) }; }
      createMediaStreamSource() { return { connect() {} }; }
      async close() {}
    },
  });
  let appSpeaks = true;
  const { hooks } = panel();
  hooks.busy = () => appSpeaks;
  hooks.interruptible = () => appSpeaks;
  hooks.interrupt = () => { appSpeaks = false; stopped++; };
  const listener = new Listener();
  const listening = listener.listen(hooks);
  await mic.grant();
  await listening;
  const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
  return {
    listener, wait, hooks,
    say: (value: number) => { level = value; },
    talk: () => { appSpeaks = true; },
    interrupted: () => stopped,
  };
}

test('hablar sostenido encima la hace callar, dos veces; una tos no', async () => {
  const app = await speaking();
  app.say(0.2);
  await app.wait(150);
  app.say(0);
  await app.wait(400);
  assert.equal(app.interrupted(), 0, 'una tos no interrumpe');
  app.say(0.2);
  await app.wait(600);
  assert.equal(app.interrupted(), 1);
  assert.equal(app.listener.mode, 'dictate', 'lo dicho ya es el mensaje, sin la frase');
  app.listener.stop();
});

test('sin permiso para interrumpir, como con parlantes, la voz encima se descarta', async () => {
  const app = await speaking();
  app.hooks.interruptible = () => false;
  app.say(0.2);
  await app.wait(600);
  assert.equal(app.interrupted(), 0);
  assert.equal(app.listener.mode, 'wake');
  app.listener.stop();
});
