import { localize } from './i18n';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [svelte({ preprocess: { markup: localize } })],
  clearScreen: false,
  server: { host: '127.0.0.1', port: 1420, strictPort: true },
});
