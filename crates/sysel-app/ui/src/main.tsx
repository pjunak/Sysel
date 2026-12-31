import './styles.css';

import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import { App } from './App.tsx';

// `npm run dev` shows the window in a browser, with made-up data.
if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) {
  const { startDemo } = await import('./demo.ts');
  startDemo();
}

const root = document.getElementById('root');
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
