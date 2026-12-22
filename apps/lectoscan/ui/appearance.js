'use strict';

// The theme (the setting "Appearance"; its colours are a block in app.css). Loaded in the head before the styles, so the first
// thing drawn already has the right colours: the app sets window.LECTOSCAN_APPEARANCE when it
// makes the window (src-tauri/src/appearance.rs). A change arrives as `appearance-changed` and is
// kept for this window's reloads (switching the language), which run the app's script unchanged.
// "system" is light or black by the web view's own preference, live; the app gives it the window's.
{
  const KEY = 'lectoscan.appearance';
  const light = window.matchMedia('(prefers-color-scheme: light)');
  let choice = sessionStorage.getItem(KEY) || window.LECTOSCAN_APPEARANCE || 'black';

  const show = () => {
    const theme = choice !== 'system' ? choice : light.matches ? 'light' : 'black';
    if (document.documentElement.dataset.theme === theme) return;
    document.documentElement.dataset.theme = theme;
    // what is painted by script (the frame editor) is painted anew
    document.dispatchEvent(new Event('appearance'));
  };

  show();
  light.addEventListener('change', show);
  window.__TAURI__.event.listen('appearance-changed', (e) => {
    choice = e.payload;
    sessionStorage.setItem(KEY, choice);
    show();
  });
}
