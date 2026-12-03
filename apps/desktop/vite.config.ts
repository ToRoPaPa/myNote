import { readdirSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath, URL } from 'node:url';
import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';
import tailwindcss from '@tailwindcss/vite';

const pdfRoot = dirname(createRequire(import.meta.url).resolve('pdfjs-dist/package.json'));
const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [vue(), tailwindcss(), {
    name: 'offline-pdf-assets',
    generateBundle() {
      for (const dir of ['cmaps', 'standard_fonts']) {
        for (const file of readdirSync(join(pdfRoot, dir))) {
          this.emitFile({ type: 'asset', fileName: `pdf-assets/${dir}/${file}`, source: readFileSync(join(pdfRoot, dir, file)) });
        }
      }
    },
    configureServer(server) {
      server.middlewares.use('/pdf-assets', (req, res, next) => {
        const path = req.url?.match(/^\/(cmaps|standard_fonts)\/([\w.-]+\.(?:bcmap|pfb|ttf))$/);
        if (!path) return next();
        try {
          res.end(readFileSync(join(pdfRoot, path[1], path[2])));
        } catch {
          next();
        }
      });
    },
  }],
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
