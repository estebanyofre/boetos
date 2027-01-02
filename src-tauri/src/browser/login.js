({ origin, user, password }) => {
  // El origen exacto de la página de arriba, en el mismo paso en que se completa.
  if (window.top !== window || location.origin !== origin) return false;
  const visible = (e) => e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden';
  const fields = [...document.querySelectorAll('input[type=password]')].filter(visible);
  if (fields.length !== 1) return false;
  const pass = fields[0];
  const form = pass.form;
  const away = (target) => target !== null && new URL(target, location.href).origin !== origin;
  if (form && (away(form.getAttribute('action'))
    || [...form.querySelectorAll('[formaction]')].some((e) => away(e.getAttribute('formaction'))))) return false;
  const inputs = [...(form || document).querySelectorAll('input')]
    .filter((e) => visible(e) && ['text', 'email', 'tel'].includes(e.type));
  const name = inputs.filter((e) => e.compareDocumentPosition(pass) & Node.DOCUMENT_POSITION_FOLLOWING).pop();
  const set = (e, value) => {
    e.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, value);
    e.dispatchEvent(new Event('input', { bubbles: true }));
    e.dispatchEvent(new Event('change', { bubbles: true }));
  };
  if (name) set(name, user);
  set(pass, password);
  if (form) form.requestSubmit();
  return true;
}
