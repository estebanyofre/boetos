import type { DemoActivity } from '../visual-host';

type Animation = {
  fallback?: string;
  loop?: number;
  time?: number;
};

export const catalog = {
  ready: {},
  thinking: { fallback: 'ready', loop: 2500 },
  analyzing: { fallback: 'thinking', loop: 3000 },
  executing: { fallback: 'thinking' },
  success: { time: 1500 },
  success_soft: { fallback: 'success', time: 1500 },
  standby: { fallback: 'ready', loop: 3000 },
  stopping: { fallback: 'thinking', loop: 2000 },
  error: { time: 10_000 },
  warning: { fallback: 'error', time: 10_000 },
  tooling: { fallback: 'thinking', loop: 2000 },
  listening: { fallback: 'ready', loop: 1600 },
  approval: { fallback: 'ready' },
  look: {},
  tap: { fallback: 'ready', time: 250 },
  dragged: { fallback: 'held' },
  grabbed: { fallback: 'held', time: 200 },
  held: {},
  falling: { fallback: 'landing', time: 250 },
  landing: { time: 500 },
} as const satisfies Record<string, Animation>;

export type AnimationId = keyof typeof catalog;
export const animationIds = Object.keys(catalog) as AnimationId[];
export const animation = (id: AnimationId): Animation => catalog[id];

/** Etapa de lo delegado desde un chat; la publica el host a partir de hechos observados. */
export type DelegationStage = 'planning' | 'delegating' | 'waiting_for_tool' | 'consolidating';

export const delegationAnimation: Record<DelegationStage, AnimationId> = {
  planning: 'thinking',
  // Respaldo de `delegating`, igual que en las tareas.
  delegating: 'executing',
  waiting_for_tool: 'tooling',
  consolidating: 'analyzing',
};

export function animationFor(activity: DemoActivity): AnimationId {
  switch (activity.state) {
    case 'queued': return 'thinking';
    case 'running':
      switch (activity.stage) {
        case 'preparing_input':
        case 'verifying':
        case 'repairing':
        case 'consolidating': return 'analyzing';
        case 'streaming':
        // El catálogo (ANIMATION_CATALOG.md) fija `executing` como respaldo
        // de la animación `delegating`, que aún no trae el personaje.
        case 'delegating': return 'executing';
        case 'planning':
        default: return 'thinking';
      }
    case 'cancelling': return 'stopping';
    case 'completed': return activity.warnings ? 'success_soft' : 'success';
    case 'failed': return 'error';
    case 'interrupted': return 'warning';
    default: return 'ready';
  }
}
