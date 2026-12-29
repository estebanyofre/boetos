import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  // El Markdown y la lectura de los mensajes se comparten con el escritorio (`../src/shared`):
  // una sola copia de Svelte para los dos lados.
  resolve: { dedupe: ['svelte', 'marked', 'mermaid'] },
  server: { port: 1430, strictPort: true },
  build: { target: 'chrome105' },
});
