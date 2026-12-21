import { fileURLToPath } from 'node:url';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    target: ['chrome105', 'safari15'],
    rollupOptions: {
      input: {
        avatar: fileURLToPath(new URL('./avatar.html', import.meta.url)),
        panel: fileURLToPath(new URL('./panel.html', import.meta.url)),
        workflows: fileURLToPath(new URL('./workflows.html', import.meta.url)),
        splash: fileURLToPath(new URL('./splash.html', import.meta.url)),
      },
    },
  },
});
