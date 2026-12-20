/** Estado del diálogo de confirmación compartido por todo el panel. */
export const confirmState = $state<{ open: boolean; message: string; resolve?: (ok: boolean) => void }>({
  open: false,
  message: '',
});

/**
 * Pide confirmación con una ventana modal antes de una acción destructiva. Devuelve `true` solo
 * si la persona la acepta; cancelar, Escape o abrir otra confirmación encima devuelve `false`.
 */
export function confirmAction(message: string): Promise<boolean> {
  confirmState.resolve?.(false);
  return new Promise<boolean>((resolve) => {
    confirmState.message = message;
    confirmState.resolve = resolve;
    confirmState.open = true;
  });
}

/** Cierra el diálogo con la respuesta de la persona. */
export function answerConfirm(ok: boolean) {
  const resolve = confirmState.resolve;
  confirmState.resolve = undefined;
  confirmState.open = false;
  resolve?.(ok);
}
