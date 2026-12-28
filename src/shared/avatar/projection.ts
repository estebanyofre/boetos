import { animation, animationFor, delegationAnimation, type AnimationId, type DelegationStage } from './catalog';
import { idle, type ChatPhase, type DemoActivity, type GestureEvent } from '../visual-host';

const work = new Set<AnimationId>(['thinking', 'analyzing', 'executing', 'tooling', 'stopping']);
const results = new Set<AnimationId>(['success', 'success_soft', 'error', 'warning']);
const standbyAfter = 5 * 60_000;
const greetAfter = 10 * 60_000;

export type Visual = { pose: AnimationId; badge: boolean; greeting: boolean; replay: number };
export const ready: Visual = { pose: 'ready', badge: false, greeting: false, replay: 0 };

export function avatarProjection(update: (visual: Visual) => void) {
  let activity = idle;
  let motion = ready;
  let clock = 0;
  let changedAt = 0;
  let presentedAt = 0;
  let lastInteraction = performance.now();
  let lastGreet = -Infinity;
  let lastActivityPose: AnimationId = 'ready';
  let interaction: AnimationId | undefined;
  let resultSeen = false;
  let visible = false;
  let reduced = false;
  let hovered = false;
  let hasGreeting = false;
  let resumeAt = 0;
  let listening = false;
  let approval = false;
  let chat: ChatPhase = 'idle';
  let delegated: DelegationStage | null = null;

  function draw(pose: AnimationId, greeting = false, badge = motion.badge) {
    if (pose === motion.pose && greeting === motion.greeting && badge === motion.badge) return;
    if (pose !== motion.pose) presentedAt = performance.now();
    motion = { pose, badge, greeting, replay: motion.replay + 1 };
    update(motion);
  }

  function schedule(delay: number, callback = resolve) {
    clock = window.setTimeout(callback, Math.max(0, delay));
  }

  function resolve() {
    clearTimeout(clock);
    if (!visible || interaction) return;
    const now = performance.now();
    // Una respuesta pendiente gana a todo salvo al gesto y al micrófono (ANIMATION_CATALOG.md).
    if (approval && !listening) {
      draw('approval', false, false);
      return;
    }
    // Sin trabajo de tareas dicta lo delegado y, si no hay, la respuesta del chat: razonando,
    // escribiendo o con una herramienta.
    let target = animationFor(activity);
    if (target === 'ready' && delegated) target = delegationAnimation[delegated];
    else if (target === 'ready' && chat !== 'idle') {
      target = chat === 'thinking' ? 'thinking' : chat === 'writing' ? 'executing' : 'tooling';
    }
    if (work.has(target)) {
      const stable = changedAt + (work.has(motion.pose) ? 150 : 300);
      const held = work.has(motion.pose) ? presentedAt + 600 : 0;
      const earliest = Math.max(stable, held, resumeAt + 300);
      if (now < earliest && motion.pose !== target) {
        schedule(earliest - now);
        return;
      }
      draw(target, false, false);
      return;
    }

    if (results.has(target) && !resultSeen) {
      if (work.has(motion.pose) && now < presentedAt + 600) {
        schedule(presentedAt + 600 - now);
        return;
      }
      draw(target, false, target !== 'success');
      schedule(presentedAt + animation(target).time! - now, () => {
        resultSeen = true;
        lastInteraction = performance.now();
        resolve();
      });
      return;
    }

    if (!resultSeen && work.has(motion.pose) && now < presentedAt + 600) {
      schedule(presentedAt + 600 - now);
      return;
    }
    const asleep = now >= lastInteraction + standbyAfter;
    const next = listening ? 'listening' : asleep ? 'standby' : hovered && !reduced && !hasGreeting ? 'look' : 'ready';
    const greeting = next === 'ready' && (motion.greeting || (hasGreeting && now >= lastGreet + greetAfter));
    if (greeting && !motion.greeting) lastGreet = now;
    hasGreeting = false;
    draw(next, greeting, resultSeen && target !== 'success');
    if (!asleep) schedule(lastInteraction + standbyAfter - now);
  }

  function interact(pose: AnimationId, next?: () => void) {
    clearTimeout(clock);
    interaction = pose;
    draw(pose);
    const time = animation(pose).time;
    if (time !== undefined) schedule(time, next);
  }

  function finishGesture() {
    interaction = undefined;
    resumeAt = performance.now();
    // A held pose must clear immediately; work still waits for its normal entry delay.
    if (work.has(animationFor(activity))) draw('ready', false, false);
    resolve();
  }

  return {
    activity(value: DemoActivity) {
      const next = animationFor(value);
      if (value.state === activity.state && value.stage === activity.stage && next === lastActivityPose) return;
      lastInteraction = changedAt = performance.now();
      if (next !== lastActivityPose) resultSeen = false;
      activity = value;
      lastActivityPose = next;
      if (!interaction) resolve();
    },
    visible(value: boolean) {
      if (visible === value) return;
      visible = value;
      clearTimeout(clock);
      interaction = undefined;
      hovered = false;
      if (!visible) return;
      lastInteraction = performance.now();
      hasGreeting = true;
      if (!work.has(animationFor(activity)) && !results.has(animationFor(activity))) resolve();
      else {
        draw('ready');
        changedAt = performance.now();
        resolve();
      }
    },
    reduced(value: boolean) {
      reduced = value;
      if (!interaction) resolve();
      else if (reduced && interaction === 'grabbed') interact('held');
      else if (reduced && ['tap', 'falling', 'landing'].includes(interaction)) {
        clearTimeout(clock);
        finishGesture();
      }
    },
    /** Fase de la respuesta del chat (la manda el panel). */
    chat(value: ChatPhase) {
      if (chat === value) return;
      chat = value;
      lastInteraction = changedAt = performance.now();
      if (value !== 'idle') resultSeen = false;
      if (!interaction) resolve();
    },
    /** Etapa de lo delegado desde un chat (la manda el host); `null` si no hay nada en curso. */
    delegation(value: DelegationStage | null) {
      if (delegated === value) return;
      delegated = value;
      lastInteraction = changedAt = performance.now();
      if (value) resultSeen = false;
      if (!interaction) resolve();
    },
    /** Se oyó la frase de activación: una reacción corta, salvo que ya haya otra o haya movimiento reducido. */
    wake() {
      if (!visible || reduced || interaction) return;
      lastInteraction = performance.now();
      interact('tap', finishGesture);
    },
    /** Alguna pausa de workflow espera a la persona. */
    approval(value: boolean) {
      if (approval === value) return;
      approval = value;
      lastInteraction = performance.now();
      if (!interaction) resolve();
    },
    /** Micrófono abierto: con el avatar libre, pasa a la pose «escuchando». */
    listening(value: boolean) {
      if (listening === value) return;
      listening = value;
      lastInteraction = performance.now();
      if (!interaction) resolve();
    },
    hover(value: boolean) {
      if (hovered === value) return;
      hovered = value;
      if (value && motion.pose === 'standby') hasGreeting = true;
      lastInteraction = performance.now();
      if (!interaction) resolve();
    },
    gesture(event: GestureEvent) {
      if (!visible) return;
      lastInteraction = performance.now();
      switch (event) {
        case 'gesture_click':
          hasGreeting = true;
          if (['error', 'warning'].includes(animationFor(activity))) resultSeen = true;
          if (reduced) finishGesture();
          else interact('tap', finishGesture);
          break;
        case 'gesture_drag_started':
          interact('dragged');
          break;
        case 'gesture_hang_started':
          if (reduced) interact('held');
          else interact('grabbed', () => interact('held'));
          break;
        case 'gesture_released':
          if (reduced) finishGesture();
          else interact('falling', () => interact('landing', finishGesture));
          break;
        case 'gesture_cancelled':
          if (reduced) finishGesture();
          else interact('landing', finishGesture);
          break;
      }
    },
    dispose() {
      clearTimeout(clock);
    },
  };
}
