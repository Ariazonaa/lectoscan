// macOS asks for permission to prepare addressed drafts in Mail. The system prompt
// uses the OS language, independently of the language selected in the window.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';

const read = (file) => readFileSync(new URL(file, import.meta.url), 'utf8');
const out = new URL('src-tauri/gen/mail/', import.meta.url);
mkdirSync(out, { recursive: true });
const key = 'NSAppleEventsUsageDescription';
for (const lang of ['de', 'en', 'fr', 'es', 'it']) {
  const texts = JSON.parse(read('../../crates/lectoscan-app/locales/' + lang + '.json'));
  const reason = texts['after.email_hint.mac'];
  writeFileSync(new URL(lang + '.strings', out), '"' + key + '" = ' + JSON.stringify(reason) + ';\n');
  if (lang === 'en') {
    const xml = reason.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
    const entry = '<key>' + key + '</key><string>' + xml + '</string>';
    writeFileSync(new URL('Info.plist', out), read('src-tauri/Info.plist').replace('</dict>', () => entry + '\n</dict>'));
  }
}
