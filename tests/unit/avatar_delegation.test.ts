// Proyección de las etapas de una delegación en la pose del avatar (TK #148).
import assert from 'node:assert/strict';
import { mock, test } from 'node:test';
import { avatarProjection, type Visual } from '../../src/shared/avatar/projection.ts';

function setup() {
  mock.timers.enable({ apis: ['setTimeout'] });
  let now = 0;
  mock.method(performance, 'now', () => now);
  globalThis.window = globalThis as unknown as Window & typeof globalThis;
  let pose = 'ready';
  const projection = avatarProjection((visual: Visual) => (pose = visual.pose));
  const pass = () => {
    now += 1000;
    mock.timers.tick(1000);
  };
  projection.visible(true);
  pass();
  return { projection, pass, pose: () => pose };
}

test('cada etapa tiene su pose, gana a la fase del chat y al terminar vuelve a la anterior', () => {
  const { projection, pass, pose } = setup();
  projection.chat('tool');
  pass();
  const before = pose();
  const expected = { planning: 'thinking', delegating: 'executing', waiting_for_tool: 'tooling', consolidating: 'analyzing' };
  for (const [stage, want] of Object.entries(expected)) {
    projection.delegation(stage as keyof typeof expected);
    pass();
    assert.equal(pose(), want, stage);
  }
  projection.delegation(null);
  pass();
  assert.equal(pose(), before);
  projection.chat('idle');
  pass();
  assert.equal(pose(), 'ready');
  projection.dispose();
  mock.reset();
});
