'use strict';

// Window texts: the app hands over every text of the active language (crates/lectoscan-app/
// locales/*.json); T(key, args) fills {name} placeholders. Static texts in the HTML carry
// data-i18n (text), data-i18n-title, data-i18n-placeholder or data-i18n-aria (aria-label).
// `platform` (windows, mac, linux) comes along: the texts are already this system's wording.
const I18N = { lang: 'de', strings: {}, platform: 'windows' };

function T(key, args) {
  const s = I18N.strings[key];
  if (typeof s !== 'string') return key;
  if (!args) return s;
  return s.replace(/\{(\w+)\}/g, (m, name) => (name in args ? String(args[name]) : m));
}

function translatePage() {
  document.documentElement.lang = I18N.lang;
  // app.css: no live blur on Linux
  document.documentElement.dataset.platform = I18N.platform;
  for (const el of document.querySelectorAll('[data-i18n]')) el.textContent = T(el.dataset.i18n);
  for (const el of document.querySelectorAll('[data-i18n-title]')) el.title = T(el.dataset.i18nTitle);
  for (const el of document.querySelectorAll('[data-i18n-placeholder]')) el.placeholder = T(el.dataset.i18nPlaceholder);
  for (const el of document.querySelectorAll('[data-i18n-aria]')) el.setAttribute('aria-label', T(el.dataset.i18nAria));
}

// Loads the texts, translates the page and reloads it whenever the language is switched.
async function loadTexts() {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  Object.assign(I18N, await invoke('i18n'));
  translatePage();
  listen('language-changed', () => window.location.reload());
}
