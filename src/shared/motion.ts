export const duration = { instant: 80, fast: 150, base: 240, slow: 400 } as const;
export const ease = {
  out: 'cubic-bezier(0.2, 0, 0, 1)',
  in: 'cubic-bezier(0.3, 0, 1, 1)',
  inOut: 'cubic-bezier(0.4, 0, 0.2, 1)',
} as const;
export const spring = { gentle: { stiffness: 0.08, damping: 0.6 } } as const;

export const motionStyle = `--motion-base:${duration.base}ms;--motion-fast:${duration.fast}ms;--motion-out:${ease.out};`;
