import { fileURLToPath, URL } from 'node:url';
import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';
import tailwindcss from '@tailwindcss/vite';

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [vue(), tailwindcss()],
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
    },
  },
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (
            id.includes('@tiptap/') ||
            id.includes('prosemirror') ||
            id.includes('lowlight') ||
            id.includes('highlight.js')
          ) {
            return 'tiptap';
          }
          if (id.includes('codemirror') || id.includes('@codemirror/') || id.includes('@lezer/')) {
            return 'codemirror';
          }
          if (
            id.includes('markdown-it') ||
            id.includes('turndown') ||
            id.includes('dompurify')
          ) {
            return 'markdown';
          }
          if (id.includes('pdfjs-dist')) {
            return 'pdfjs';
          }
        },
      },
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: 'ws',
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
});
