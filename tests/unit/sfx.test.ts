// El audio del avatar se abre para sonar y se suspende al terminar: abierto gasta CPU todo el día.
import assert from 'node:assert/strict';
import { test } from 'node:test';

const calls: string[] = [];
const playing: { onended?: () => void }[] = [];
const node = () => ({
  gain: { setValueAtTime() {}, exponentialRampToValueAtTime() {} },
  connect(next: unknown) { return next; },
});
class FakeAudio {
  state = 'running';
  currentTime = 0;
  destination = {};
  createGain = node;
  createOscillator() {
    const osc = { ...node(), frequency: { value: 0 }, start() {}, stop() {}, onended: undefined as (() => void) | undefined };
    playing.push(osc);
    return osc;
  }
  async resume() { calls.push('resume'); }
  async suspend() { calls.push('suspend'); }
}
Object.assign(globalThis, {
  AudioContext: FakeAudio,
  localStorage: { getItem: () => null, setItem() {} },
});
const { playEffectSound, playPoseSound } = await import('../../src/shared/avatar/sfx.ts');

test('el audio se suspende recién cuando termina la última nota, y vuelve a sonar después', async (t) => {
  let now = 1000;
  t.mock.method(performance, 'now', () => now);
  playPoseSound('tap');
  assert.deepEqual([calls, playing.length], [['resume'], 2]);
  // Otro sonido que empieza antes de que termine el primero lo mantiene abierto.
  now += 400;
  playEffectSound('appear');
  playing.slice(0, 2).forEach((osc) => osc.onended?.());
  assert.ok(!calls.includes('suspend'));
  playing.slice(2).forEach((osc) => osc.onended?.());
  assert.equal(calls.at(-1), 'suspend');
  now += 400;
  playPoseSound('tap');
  assert.equal(calls.at(-1), 'resume');
});
