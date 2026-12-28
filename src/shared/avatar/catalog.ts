import type { DemoActivity } from '../visual-host';

type Animation = {
  label: string;
  trigger: string;
  segments: string;
  description: string;
  reduced: string;
  fallback?: string;
  loop?: number;
  time?: number;
};

export const catalog = {
  ready: { label: 'Listo', trigger: 'Sin tarea activa', segments: 'Saludo → reposo', description: 'Saludo breve y parpadeo ocasional.', reduced: 'Sonrisa quieta.' },
  thinking: { label: 'Pensando', trigger: 'En cola, enviando o planificando', segments: 'Entrada → bucle → salida', description: 'Mano en el mentón, bombilla y engranaje.', reduced: 'Mano en el mentón con bombilla.', fallback: 'ready', loop: 2500 },
  analyzing: { label: 'Analizando', trigger: 'Preparando, verificando, reparando o consolidando', segments: 'Entrada → bucle → salida', description: 'Consulta datos en el visor holográfico.', reduced: 'Pose frente al visor.', fallback: 'thinking', loop: 3000 },
  executing: { label: 'Ejecutando', trigger: 'Llegan fragmentos del borrador; también respalda la delegación', segments: 'Entrada → pulsos → salida', description: 'El teclado responde a los fragmentos, y se detiene cuando dejan de llegar. Sin fragmentos, mantiene la pose sobre el teclado.', reduced: 'Pose sobre el teclado.', fallback: 'thinking' },
  success: { label: 'Completado', trigger: 'Resultado confirmado sin avisos', segments: 'Una vez → listo', description: 'Pulgar arriba y dos estrellas.', reduced: 'Pose de pulgar arriba.', time: 1500 },
  success_soft: { label: 'Completado con avisos', trigger: 'Resultado confirmado con avisos', segments: 'Una vez → listo con distintivo', description: 'Pulgar arriba, con un aviso discreto.', reduced: 'Pose con aviso.', fallback: 'success', time: 1500 },
  standby: { label: 'En espera', trigger: 'Cinco minutos sin actividad ni interacción', segments: 'Entrada → tres bucles → reposo', description: 'Cierra los ojos; las Z dejan de moverse tras tres ciclos.', reduced: 'Pose dormida sin bucles.', fallback: 'ready', loop: 3000 },
  stopping: { label: 'Deteniendo', trigger: 'Cancelación pendiente', segments: 'Entrada → bucle → salida', description: 'Levanta la palma y muestra un reloj.', reduced: 'Pose de alto con reloj.', fallback: 'thinking', loop: 2000 },
  error: { label: 'Error', trigger: 'Intento fallido', segments: 'Entrada → pose', description: 'Expresión apenada y un símbolo de error.', reduced: 'Pose apenada.', time: 10_000 },
  warning: { label: 'Interrumpido', trigger: 'Intento interrumpido', segments: 'Entrada → pose', description: 'Expresión confundida y signo de pregunta.', reduced: 'Pose confundida.', fallback: 'error', time: 10_000 },
  tooling: { label: 'Usando una herramienta', trigger: 'El agente ejecuta una acci�n (delegar, proyecto, memoria�)', segments: 'Bucle', description: 'Llave inglesa y engranaje girando.', reduced: 'Llave inglesa quieta.', fallback: 'thinking', loop: 2000 },
  listening: { label: 'Escuchando', trigger: 'Micr�fono abierto (dictado o escucha activa)', segments: 'Bucle', description: 'Ojos atentos y ondas de sonido a los costados de la cabeza.', reduced: 'Ondas quietas.', fallback: 'ready', loop: 1600 },
  approval: { label: 'Necesita aprobación', trigger: 'Un workflow espera tu respuesta', segments: 'Pose', description: 'Levanta la mano con un escudo.', reduced: 'Pose con mano levantada.', fallback: 'ready' },
  look: { label: 'Mirar', trigger: 'Cursor sobre el avatar listo', segments: 'Mientras dure el hover', description: 'La mirada acompaña al puntero.', reduced: 'Reacción desactivada.' },
  tap: { label: 'Toque', trigger: 'Clic breve confirmado por el host', segments: 'Una vez', description: 'Salto de sorpresa al abrir el panel.', reduced: 'Reacción desactivada.', fallback: 'ready', time: 250 },
  dragged: { label: 'Arrastrado', trigger: 'El movimiento supera 6 px antes de 500 ms', segments: 'Entrada → inclinación', description: 'Los pies rozan el suelo y el cuerpo se inclina.', reduced: 'Pose inclinada estática.', fallback: 'held' },
  grabbed: { label: 'Agarrado', trigger: 'El host confirma 500 ms de pulsación', segments: 'Una vez → colgado', description: 'Se sobresalta y levanta los brazos.', reduced: 'Pasa directo a colgado.', fallback: 'held', time: 200 },
  held: { label: 'Colgado', trigger: 'Mientras el host mantiene el agarre', segments: 'Balanceo reactivo', description: 'Se balancea desde el punto de agarre.', reduced: 'Pose colgada estática.' },
  falling: { label: 'Cayendo', trigger: 'Suelta tras arrastre o agarre', segments: 'Una vez → aterrizando', description: 'Breve caída dentro del margen transparente.', reduced: 'Vuelve directo al estado actual.', fallback: 'landing', time: 250 },
  landing: { label: 'Aterrizando', trigger: 'Fin de la caída o gesto cancelado', segments: 'Una vez → estado actual', description: 'Aplasta, rebota y levanta burbujas.', reduced: 'Vuelve directo al estado actual.', time: 500 },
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
