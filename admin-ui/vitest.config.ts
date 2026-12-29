import { defineConfig } from 'vitest/config';
import path from 'path';

export default defineConfig({
  // Prevent Vitest from discovering ancestor postcss.config.* files in nested
  // checkouts, matching vite.config.ts.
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
  // Allow the single shared CLI-JSON fixture at the repository root to be read
  // by read-only consumer tests in this workspace.
  server: {
    fs: {
      allow: [path.resolve(__dirname, '..')],
    },
  },
  test: {
    environment: 'jsdom',
    globals: true,
    include: ['src/**/*.test.ts', 'src/**/*.test.tsx'],
  },
});
