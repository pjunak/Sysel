import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react()],
  // The WebView2 of Windows keeps itself up to date.
  build: { target: 'chrome140' },
  server: { port: 1430, strictPort: true, fs: { allow: ['.', '../icons'] } },
});
