({ url, n, text }) => {
  // En el mismo paso en que actúa: si la página cambió, no hace nada.
  if (window.top !== window || location.href !== url) return false;
  const e = document.querySelector(`[data-boetos-n="${Number(n)}"]`);
  if (!e) return false;
  if (text === undefined) {
    e.click();
    return true;
  }
  if (e.type === 'password' || !('value' in e)) return false;
  e.focus();
  const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), 'value');
  if (setter && setter.set) setter.set.call(e, text);
  else e.value = text;
  e.dispatchEvent(new Event('input', { bubbles: true }));
  e.dispatchEvent(new Event('change', { bubbles: true }));
  return true;
}
