/** Estado del diálogo de confirmación compartido por todo el panel. */
export const confirmState = $state<{ open: boolean; message: string; label?: string; resolve?: (ok: boolean) => void }>({
  open: false,
  message: '',
});

/**
 * Pide confirmación con una ventana modal. `label` reemplaza «Borrar» en acciones no
 * destructivas. Devuelve `true` solo si la persona acepta; cancelar o reemplazar devuelve `false`.
 */
export function confirmAction(message: string, label?: string): Promise<boolean> {
  confirmState.resolve?.(false);
  return new Promise<boolean>((resolve) => {
    confirmState.message = message;
    confirmState.label = label;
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
