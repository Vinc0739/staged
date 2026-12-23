{
  // Neueste Release: der Server reicht die Antwort von GitHub unter /release.json durch.
  // Ohne Antwort führen die Knöpfe weiter auf github.com/…/releases/latest.
  const en = document.documentElement.lang === 'en';
  const base = document.currentScript.src.replace(/site\.js.*$/, '');
  fetch(base + 'release.json').then(r => r.ok ? r.json() : Promise.reject()).then(r => {
    const file = r.assets.find(a => a.name.endsWith('-setup.exe'));
    const from = 'https://github.com/Vinc0739/staged/releases/download/';
    if (!file || !file.browser_download_url.startsWith(from)) return;
    const mb = (file.size / 1e6).toLocaleString(en ? 'en' : 'de', { maximumFractionDigits: 0 });
    for (const a of document.querySelectorAll('[data-download]')) a.href = file.browser_download_url;
    for (const p of document.querySelectorAll('[data-version]')) p.textContent = en
      ? `Version ${r.tag_name.replace(/^v/, '')}, ${mb} MB, for Windows 10 and 11. Free and open source.`
      : `Version ${r.tag_name.replace(/^v/, '')}, ${mb} MB, für Windows 10 und 11. Kostenlos und Open Source.`;
  }).catch(() => {});

  // Startbereich: eine Rolle wählen. patterns.js hört auf „role“ und formt die Punkte dazu.
  const roles = [...document.querySelectorAll('.roles button')];
  const pick = i => {
    roles.forEach((b, k) => b.setAttribute('aria-pressed', k === i));
    document.querySelectorAll('.caps p').forEach((p, k) => { p.hidden = k !== i; });
    document.querySelectorAll('.role').forEach((d, k) => { d.hidden = k !== i; });
  };
  roles.forEach((b, i) => {
    b.addEventListener('click', () => document.dispatchEvent(new CustomEvent('role', { detail: { i, by: 'hand' } })));
  });
  document.addEventListener('role', e => pick(e.detail.i));

  // Theme-Auswahl: färbt die Seite um und zeigt die App im selben Theme.
  const root = document.documentElement, shot = document.getElementById('theme-shot');
  const start = shot.innerHTML, before = root.dataset.theme;
  const keys = ['canvas', 'side', 'active', 'line', 'strong', 'fg', 'muted', 'accent', 'link', 'on'];
  const buttons = [...document.querySelectorAll('.list button')];
  for (const b of buttons) b.addEventListener('click', () => {
    for (const o of buttons) o.setAttribute('aria-pressed', o === b);
    const t = b.dataset.theme ? JSON.parse(b.dataset.theme) : null;
    for (const k of keys) t ? root.style.setProperty('--' + k, t[k]) : root.style.removeProperty('--' + k);
    // Die übrigen Screenshots gibt es hell und dunkel: den passenden Modus zeigen.
    if (t) root.dataset.theme = t.dark ? 'dark' : 'light';
    else if (before) root.dataset.theme = before;
    else delete root.dataset.theme;
    if (!t) { shot.innerHTML = start; return; }
    const img = new Image(1600, 1000);
    img.alt = (en ? 'Staged with the theme ' : 'Staged mit dem Theme ') + t.name;
    img.src = `${base}img/theme-${t.id}.webp`;
    const box = document.createElement('div');
    box.className = 'shot app';
    box.append(img);
    shot.replaceChildren(box);
  });
}
