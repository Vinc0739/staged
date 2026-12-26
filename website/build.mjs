// Baut die Website nach dist/: node website/build.mjs
// src/page.html enthält beide Sprachen als {{Deutsch|English}}, [[bild|alt de|alt en]] setzt
// einen Screenshot (hell und dunkel) ein, @/ steht für den Wurzelordner der Seite.
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';

const here = new URL('./', import.meta.url);
const src = p => new URL('src/' + p, here);
const dist = new URL('dist/', here);
const site = (process.env.SITE_URL || '').replace(/\/$/, '');

const esc = s => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
const themes = JSON.parse(readFileSync(src('themes.json'), 'utf8'));

// VP8-Kopf: Breite und Höhe, damit beim Laden nichts springt.
const size = name => {
  const b = readFileSync(src(`img/${name}.webp`));
  if (b.toString('latin1', 12, 16) !== 'VP8 ') throw new Error(`${name}: kein einfaches WebP`);
  return [b.readUInt16LE(26) & 0x3fff, b.readUInt16LE(28) & 0x3fff];
};

let first = true;
const shot = (name, alt) => {
  const eager = first;
  first = false;
  // Die Tagesabschnitte tragen immer dasselbe Theme, also gibt es dort nur ein Bild.
  if (name.startsWith('tag_')) {
    const [w, h] = size(name);
    return `<div class="shot ${name}"><img src="@/img/${name}.webp" width="${w}" height="${h}" alt="${esc(alt)}" loading="lazy"></div>`;
  }
  const full = name === 'editor' || name.startsWith('role_');
  return `<div class="shot ${full ? 'app' : name}">${['light', 'dark'].map(mode => {
    const [w, h] = size(`${name}-${mode}`);
    const set = full ? ` srcset="@/img/${name}-${mode}-small.webp 960w, @/img/${name}-${mode}.webp ${w}w" sizes="(min-width:1500px) 1280px, (max-width:640px) 210vw, 88vw"` : '';
    return `<img class="only-${mode}" src="@/img/${name}-${mode}.webp"${set} width="${w}" height="${h}" alt="${esc(alt)}"${eager ? '' : ' loading="lazy"'}>`;
  }).join('')}</div>`;
};

const button = (t, label, colors, pressed) =>
  `<button type="button" aria-pressed="${pressed}"${t ? ` data-theme="${esc(JSON.stringify(t))}"` : ''}>${esc(label)}<i aria-hidden="true">${colors.map(c => `<b style="background:${c}"></b>`).join('')}</i></button>`;

rmSync(dist, { recursive: true, force: true });
mkdirSync(new URL('en/', dist), { recursive: true });
for (const p of ['img', 'fonts', 'vendor', 'style.css', 'site.js', 'patterns.js']) cpSync(src(p), new URL(p, dist), { recursive: true });

const page = readFileSync(src('page.html'), 'utf8');
for (const [i, lang] of ['de', 'en'].entries()) {
  first = true;
  const list = [
    button(null, 'Staged', ['#121212', '#e6e6e6', '#4493f8'], true),
    ...themes.map(t => button(t, t.name.replace(', medium', ''), [t.canvas, t.fg, t.accent], false)),
  ].join('');
  const url = l => `${site}/${l === 'de' ? '' : 'en/'}`;
  const head = site ? [
    `<link rel="canonical" href="${url(lang)}">`,
    ...['de', 'en'].map(l => `<link rel="alternate" hreflang="${l}" href="${url(l)}">`),
    `<meta property="og:image" content="${site}/img/og.png">`,
    '<meta name="twitter:card" content="summary_large_image">',
  ].join('\n') : '';
  const html = page
    .replace(/\[\[(\w+)\|([^|\]]+)\|([^|\]]+)\]\]/g, (_, name, ...alt) => shot(name, alt[i]))
    .replace(/\{\{([^|]*?)\|([\s\S]*?)\}\}/g, (_, ...text) => text[i])
    .replace('<!--themes-->', () => list)
    .replace('<!--head-->', head)
    .replaceAll('\u200b', '')
    .replaceAll('@/', lang === 'de' ? '' : '../');
  if (/\{\{|\}\}|\[\[\w+\|/.test(html)) throw new Error('Unersetzter Platzhalter');
  writeFileSync(new URL(lang === 'de' ? 'index.html' : 'en/index.html', dist), html);
}
console.log('website/dist gebaut');
