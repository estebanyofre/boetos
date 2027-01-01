(() => {
  const clip = (text, max) => String(text || '').replace(/\s+/g, ' ').trim().slice(0, max);
  const visible = (e) => e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden';
  document.querySelectorAll('[data-boetos-n]').forEach((e) => e.removeAttribute('data-boetos-n'));
  const elements = [...document.querySelectorAll('a[href],button,input:not([type=hidden]),select,textarea,[role=button]')]
    .filter(visible)
    .slice(0, 150)
    .map((e, n) => {
      e.setAttribute('data-boetos-n', n);
      const tag = e.tagName.toLowerCase();
      const kind = tag === 'input' ? e.type : '';
      const button = ['submit', 'button', 'reset'].includes(kind);
      const label = clip(e.getAttribute('aria-label') || (e.labels && e.labels[0] && e.labels[0].innerText)
        || (button ? e.value : '') || e.innerText || e.placeholder || e.name, 100);
      const value = button || kind === 'password' || tag === 'a' || tag === 'button' ? '' : clip(e.value, 100);
      return { n, tag, kind, label, value };
    });
  const named = (pattern) => [...document.querySelectorAll('input')].some((e) => visible(e) && pattern.test(`${e.name} ${e.id}`));
  return {
    url: location.href,
    origin: location.origin,
    title: clip(document.title, 200),
    text: clip(document.body ? document.body.innerText : '', 4000),
    elements,
    captcha: !!document.querySelector('iframe[src*=recaptcha],iframe[src*=hcaptcha],iframe[src*="challenges.cloudflare"],.g-recaptcha,.h-captcha,.cf-turnstile'),
    otp: !!document.querySelector('input[autocomplete=one-time-code]') || named(/otp|2fa|totp|verification.?code/i),
    payment: !!document.querySelector('input[autocomplete^=cc-]') || named(/card.?number|cvv|cvc/i),
  };
})()
