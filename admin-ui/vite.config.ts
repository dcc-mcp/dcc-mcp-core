import path from 'path';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';
import { viteSingleFile } from 'vite-plugin-singlefile';
import { adminApiMockPlugin } from './dev-mocks';

export default defineConfig({
  // The admin-api mock plugin only attaches middleware during `vite dev`;
  // it never participates in the production single-file build, so the
  // bundle shipped through the gateway stays unchanged.
  plugins: [react(), tailwindcss(), viteSingleFile(), adminApiMockPlugin()],
  // Prevent Vite from discovering ancestor postcss.config.* files in nested
  // checkouts; @tailwindcss/vite already handles Tailwind 4 CSS processing.
  css: {
    postcss: {
      plugins: [],
    },
  },
  resolve: {
    alias: {
      '@': path.resolve(__dirname, './src'),
    },
  },
  build: {
    assetsInlineLimit: Number.MAX_SAFE_INTEGER,
    cssCodeSplit: false,
    emptyOutDir: true,
    outDir: '../crates/dcc-mcp-gateway-admin/src/generated',
  },
});
