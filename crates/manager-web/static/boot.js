// Loads the WebAssembly app (a file, not an inline script: the CSP allows no inline script).
import init from './manager_web.js';

const theme = localStorage.getItem('lw-theme');
if (theme === 'light' || theme === 'dark') {
  document.documentElement.dataset.theme = theme;
}
await init();
