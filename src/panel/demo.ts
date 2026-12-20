import type { DemoActivity, DemoStage, DemoState } from '../shared/visual-host';

export type ScenarioKey = DemoState | DemoStage | 'completed_warnings';

/**
 * Escenarios del simulador del avatar. Las etiquetas son `task.<key>` y los textos
 * largos `scenario.detail.<key>`: los resuelve el i18n, nunca texto fijado acá.
 */
export const scenarios: { key: ScenarioKey; activity: DemoActivity }[] = [
  { key: 'idle', activity: { state: 'idle', stage: null } },
  { key: 'queued', activity: { state: 'queued', stage: null } },
  ...([
    'preparing_input',
    'sending',
    'streaming',
    'verifying',
    'repairing',
    'planning',
    'delegating',
    'consolidating',
  ] as DemoStage[]).map((stage) => ({
    key: stage as ScenarioKey,
    activity: { state: 'running', stage } as DemoActivity,
  })),
  { key: 'completed', activity: { state: 'completed', stage: null } },
  { key: 'completed_warnings', activity: { state: 'completed', stage: null, warnings: true } },
  { key: 'cancelling', activity: { state: 'cancelling', stage: null } },
  { key: 'cancelled', activity: { state: 'cancelled', stage: null } },
  { key: 'failed', activity: { state: 'failed', stage: null } },
  { key: 'interrupted', activity: { state: 'interrupted', stage: null } },
];

export const samplePrompt = 'Resumí los cambios de este diff';
export const sampleFragments = [
  'La lectura de configuración ahora valida los campos ',
  'antes de iniciar la aplicación. ',
  'Si falta un valor obligatorio, se muestra un mensaje específico. ',
  'Las pruebas cubren la lectura correcta y la configuración incompleta.',
];

export const sampleDiff = [
  'diff --git a/src/config.ts b/src/config.ts',
  '--- a/src/config.ts',
  '+++ b/src/config.ts',
  '@@ -1,5 +1,9 @@',
  ' export function readConfig(raw: string) {',
  '-  return JSON.parse(raw);',
  '+  const value = JSON.parse(raw);',
  "+  if (!value.name) throw new Error('Falta el nombre');",
  '+  return value;',
  ' }',
  'diff --git a/package-lock.json b/package-lock.json',
  '--- a/package-lock.json',
  '+++ b/package-lock.json',
  '@@ -1,3 +1,3 @@',
  '-  "version": "1.0.0"',
  '+  "version": "1.0.1"',
  'diff --git a/tests/config.test.ts b/tests/config.test.ts',
  'new file mode 100644',
  '--- /dev/null',
  '+++ b/tests/config.test.ts',
  '@@ -0,0 +1,3 @@',
  "+test('falta el nombre', () => {});",
  '',
].join('\n');
