<script lang="ts">
  /** El robot del icono de Boetos, para las cabeceras. `size` en píxeles. */
  let { size = 24 }: { size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 512 512" aria-hidden="true" focusable="false">
  <defs>
    <linearGradient id="mark-back" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#23616f" /><stop offset="1" stop-color="#08212b" />
    </linearGradient>
    <linearGradient id="mark-head" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#f2fffa" /><stop offset="1" stop-color="#a3f3d9" />
    </linearGradient>
  </defs>
  <rect x="8" y="8" width="496" height="496" rx="120" fill="url(#mark-back)" />
  <rect x="248" y="108" width="16" height="40" rx="4" fill="#a8f5dc" />
  <circle cx="256" cy="96" r="24" fill="#ffd58a" />
  <g fill="#8fe6cb"><rect x="52" y="232" width="36" height="86" rx="16" /><rect x="424" y="232" width="36" height="86" rx="16" /></g>
  <rect x="90" y="142" width="332" height="240" rx="92" fill="url(#mark-head)" />
  <rect x="126" y="198" width="260" height="138" rx="64" fill="#0f2f3b" />
  <g fill="#a8f5dc"><ellipse cx="202" cy="254" rx="30" ry="34" /><ellipse cx="310" cy="254" rx="30" ry="34" /></g>
  <g fill="#fff"><circle cx="211" cy="242" r="10" /><circle cx="319" cy="242" r="10" /></g>
  <path d="M224 298Q256 322 288 298" fill="none" stroke="#a8f5dc" stroke-width="14" stroke-linecap="round" />
</svg>
