import { duration, ease } from '../motion';
import { animation, type AnimationId } from './catalog';

export function animatePose(svg: SVGSVGElement, pose: AnimationId, greeting: boolean, from: string) {
  const running = new Set<Animation>();
  let blinkTimer: ReturnType<typeof setTimeout>;
  let stopped = false;

  function play(selector: string, frames: Keyframe[], options: KeyframeAnimationOptions) {
    const item = svg.querySelector(selector)?.animate(frames, options);
    if (!item) return undefined;
    running.add(item);
    if (options.fill !== 'forwards') item.onfinish = () => running.delete(item);
    return item;
  }

  const neutral = getComputedStyle(svg.querySelector('.body-rig')!).transform;
  const body = (transforms: string[], ms: number, easing: string = ease.out) =>
    play('.body-rig', transforms.map((transform) => ({ transform })), { duration: ms, easing });

  if (pose === 'ready' && greeting) {
    play('.right-arm', [
      { transform: 'rotate(0)' }, { transform: 'rotate(-131deg)' },
      { transform: 'rotate(-106deg)' }, { transform: 'rotate(-130deg)' }, { transform: 'rotate(0)' },
    ], { duration: 1000, easing: ease.inOut });
  }

  if (pose === 'ready' || pose === 'look') {
    const scheduleBlink = () => {
      blinkTimer = setTimeout(() => {
        if (stopped) return;
        play('.eyes', [{ transform: 'scaleY(1)' }, { transform: 'scaleY(.12)' }, { transform: 'scaleY(1)' }],
          { duration: duration.fast, easing: ease.inOut });
        scheduleBlink();
      }, 4000 + Math.random() * 5000);
    };
    scheduleBlink();
  }

  switch (pose) {
    case 'tap':
      body([from, 'translateY(-8px)', neutral], animation(pose).time!);
      break;
    case 'grabbed':
      body([from, 'translateY(-5px)'], animation(pose).time!);
      break;
    case 'falling':
      body([from, 'translateY(-14px)', neutral], animation(pose).time!, ease.in);
      break;
    case 'landing':
      body([from, 'scale(1.09,.91)', 'translateY(-4px) scale(.98,1.03)', neutral], animation(pose).time!);
      play('.dust', [
        { opacity: 0, transform: 'scale(.82)' }, { opacity: 1 }, { opacity: 0, transform: 'scale(1.25)' },
      ], { duration: animation(pose).time!, easing: ease.out, fill: 'forwards' });
      break;
    case 'success':
    case 'success_soft':
      body([from, 'translateY(-7px)', neutral], duration.slow);
      play('.stars', [
        { transform: 'scale(.78)', opacity: 0 },
        { transform: 'scale(1.04)', opacity: 1, offset: .32 },
        { transform: 'scale(1.12)', opacity: 0 },
      ], { duration: animation(pose).time!, easing: ease.out, fill: 'forwards' });
      break;
    default:
      if (from !== neutral) body([from, neutral], duration.base);
  }

  const loops = { iterations: Infinity, easing: ease.inOut, duration: animation(pose).loop };
  switch (pose) {
    case 'thinking':
      play('.gear', [{ transform: 'rotate(0)' }, { transform: 'rotate(1turn)' }], { ...loops, easing: 'linear' });
      break;
    case 'analyzing':
      play('.scan', [{ transform: 'translateY(0)' }, { transform: 'translateY(17px)' }], { ...loops, direction: 'alternate' });
      break;
    case 'stopping':
      play('.clock', [{ transform: 'rotate(-8deg)' }, { transform: 'rotate(8deg)' }], { ...loops, direction: 'alternate' });
      break;
    case 'standby':
      play('.sleep', [{ opacity: 0, transform: 'translateY(4px)' }, { opacity: 1 }, { opacity: 0, transform: 'translateY(-4px)' }],
        { ...loops, iterations: 3, fill: 'forwards' });
      break;
  }

  return () => {
    stopped = true;
    clearTimeout(blinkTimer);
    running.forEach((item) => item.cancel());
  };
}
