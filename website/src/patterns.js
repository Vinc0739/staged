// Die vier Seitenhintergründe der App (Punkte, Raster, Linien, Kreuze), bewegt mit anime.js.
// Jeder Abschnitt mit data-pattern bekommt eine eigene Zeichenfläche hinter dem Inhalt.
// anime.js bewegt die Werte, gezeichnet wird nur, was gerade zu sehen ist.
{
  const { animate, createTimer, stagger, utils } = anime;
  const root = document.documentElement, main = document.querySelector('main');
  const GAP = 24, TAU = Math.PI * 2;
  const calm = matchMedia('(prefers-reduced-motion:reduce)');
  const store = { get: () => { try { return localStorage.motion; } catch { return null; } }, set: v => { try { localStorage.motion = v; } catch { /* nur Komfort */ } } };
  let moving = store.get() ? store.get() === 'on' : !calm.matches;

  // Jeder Abschnitt kann ein eigenes Theme tragen, deshalb gehören die Farben zur Fläche.
  let C = {};
  const colors = () => { for (const f of fields) f.C = read(f.el); };
  const read = el => {
    const s = getComputedStyle(el), v = k => s.getPropertyValue('--' + k).trim();
    return { mark: v('strong'), line: v('line'), fg: v('fg'), accent: v('accent'), side: v('side'), canvas: v('canvas'), label: v('muted') };
  };
  const rand = utils.random;
  const smooth = (a, b, x) => { const t = Math.min(1, Math.max(0, (x - a) / (b - a))); return t * t * (3 - 2 * t); };

  // ------------------------------------------------------------------ Muster

  /** S-Pfad des Logos in Einheiten von 0 bis 1: offener Knoten oben rechts, gefüllter unten links. */
  const S = [[1, 0], [.2, 0], [.2, .5], [.8, .5], [.8, 1], [0, 1]];
  const SLEN = S.slice(1).map((p, i) => Math.hypot(p[0] - S[i][0], p[1] - S[i][1]));
  const STOTAL = SLEN.reduce((a, b) => a + b);
  /** Abstand eines Punkts zum Pfad und die Stelle darauf (0 bis 1). */
  const nearS = (x, y) => {
    let best = [9, 0], run = 0;
    for (let i = 0; i < SLEN.length; i++) {
      const [ax, ay] = S[i], [bx, by] = S[i + 1], l = SLEN[i];
      const t = Math.min(1, Math.max(0, ((x - ax) * (bx - ax) + (y - ay) * (by - ay)) / (l * l)));
      const d = Math.hypot(x - ax - t * (bx - ax), y - ay - t * (by - ay));
      if (d < best[0]) best = [d, (run + t * l) / STOTAL];
      run += l;
    }
    return best;
  };

  const plus = (g, x, y, r, a) => {
    const c = Math.cos(a) * r, s = Math.sin(a) * r;
    g.moveTo(x - c, y - s); g.lineTo(x + c, y + s); g.moveTo(x + s, y - c); g.lineTo(x - s, y + c);
  };
  const dot = (g, x, y, r) => { g.moveTo(x + r, y); g.arc(x, y, r, 0, TAU); };

  /** Ringwellen, die vom Zeiger, von Tasten oder von selbst ausgehen. */
  const waves = f => {
    f.waves = [];
    f.wave = (x, y, size = 520, ms = 1900) => {
      const w = { x, y, r: 0, k: 1 };
      f.waves.push(w);
      animate(w, { r: size, k: 0, duration: ms, ease: 'out(2)', onComplete: () => f.waves.splice(f.waves.indexOf(w), 1) });
    };
    f.lift = (x, y) => {
      let v = 0;
      for (const w of f.waves) v = Math.max(v, w.k * (1 - Math.min(1, Math.abs(Math.hypot(x - w.x, y - w.y) - w.r) / 46)));
      return v;
    };
  };

  // Ziffern als 5 mal 7 Punkte, eine Zeile je Zahl.
  const GLYPH = { 0: [14, 17, 17, 17, 17, 17, 14], 1: [4, 12, 4, 4, 4, 4, 14], 2: [14, 17, 1, 2, 4, 8, 31], 3: [31, 2, 4, 2, 1, 17, 14], 4: [2, 6, 10, 18, 31, 2, 2], 5: [31, 16, 30, 1, 1, 17, 14], 6: [6, 8, 16, 30, 17, 17, 14], 7: [31, 1, 2, 4, 8, 8, 8], 8: [14, 17, 17, 14, 17, 17, 14], 9: [14, 17, 17, 15, 1, 2, 12] };
  const mins = s => { const [h, m] = s.split(':'); return h * 60 + +m; };
  /** Uhrzeit als Menge gefüllter Felder im Raster 25 mal 7. */
  const face = min => {
    const s = String(min / 60 | 0).padStart(2, '0') + String(Math.floor(min % 60)).padStart(2, '0'), on = new Set([12 + 2 * 25, 12 + 4 * 25]);
    [0, 6, 14, 20].forEach((x, i) => GLYPH[s[i]].forEach((bits, y) => { for (let b = 0; b < 5; b++) if (bits >> 4 - b & 1) on.add(x + b + y * 25); }));
    return on;
  };
  /** Uhr eines Tagesabschnitts: Raster, auf dem die Ziffern sitzen, und Zeit, die beim Ankommen losläuft. */
  const clock = f => {
    const c = f.el.querySelector('.clock'), r = c.getBoundingClientRect();
    f.gap = r.width / 25;
    f.ox = r.left - f.left + f.gap / 2; f.oy = r.top - f.top + f.gap / 2;
    f.time = { v: moving && !f.field.told ? mins(c.dataset.from) : mins(c.dataset.time) };
    f.to = mins(c.dataset.time);
    f.cell = m => { const i = Math.round((m.x - f.ox) / f.gap), j = Math.round((m.y - f.oy) / f.gap); return i >= 0 && i < 25 && j >= 0 && j < 7 ? i + j * 25 : -1; };
    f.digits = [];
    for (let j = 0; j < 7; j++) for (let i = 0; i < 25; i++) f.digits.push({ x: f.ox + i * f.gap, y: f.oy + j * f.gap, t: 0 });
    const on = face(f.time.v);
    f.digits.forEach((d, i) => { d.t = on.has(i) ? 1 : 0; });
    f.tick = () => { const now = face(f.time.v); f.digits.forEach((d, i) => { d.t += ((now.has(i) ? 1 : 0) - d.t) * .22; }); };
    f.run_clock = () => { if (f.time.v !== f.to) animate(f.time, { v: f.to, duration: 1900, ease: 'inOut(3)', delay: 200, onComplete: () => { f.field.told = true; } }); };
  };

  const kinds = {
    // Punkte: Das Logo als Rasterbild, ein Commit läuft hindurch.
    logo: {
      init(f) {
        waves(f);
        const wide = f.w > 900, shot = f.el.querySelector('.window').getBoundingClientRect().top - f.top;
        const size = wide ? Math.min(f.w * .4, shot * .84) : Math.min(250, f.w * .7);
        const ox = wide ? f.w - size - f.w * .05 : f.w * .5 - size / 2, oy = wide ? (shot - size) / 2 : 36;
        f.gap = wide ? 14 : 9;
        f.cx = ox + size / 2; f.cy = oy + size / 2;
        f.marks = f.lattice(f.gap).map(m => {
          const u = (m.x - ox) / size, v = (m.y - oy) / size, a = .16, x = (u - a) / (1 - 2 * a), y = (v - a) / (1 - 2 * a);
          const [d, at] = nearS(x, y);
          const open = Math.hypot(x - 1, y), full = Math.hypot(x, y - 1);
          let k = 1 - smooth(.035, .13, d);
          k = Math.max(k, 1 - smooth(.03, .09, Math.abs(open - .13)), 1 - smooth(.12, .2, full));
          if (open < .07) k = 0;
          return { ...m, k, at, s: moving ? 0 : 1 };
        });
        f.pulse = { t: moving ? -.2 : .5 };
      },
      start(f) {
        const cols = f.cols, n = f.marks.length;
        animate(f.marks, { s: 1, duration: 800, ease: 'out(3)', delay: stagger(14, { grid: [cols, Math.ceil(n / cols)], from: Math.round(f.cx / f.gap) + cols * Math.round(f.cy / f.gap) }) });
        animate(f.pulse, { t: 1.2, duration: 4200, ease: 'inOut(2)', loop: true, loopDelay: 300, delay: 900 });
      },
      draw(f, g) {
        const near = f.mouse, base = f.gap * .075 + .15, big = f.gap * .5;
        for (const pass of [0, 1]) {
          g.beginPath();
          for (const m of f.marks) {
            let x = m.x, y = m.y;
            const hot = m.k > .05 ? m.k * Math.max(0, 1 - Math.abs(m.at - f.pulse.t) / .13) : 0;
            const lift = f.waves.length ? f.lift(x, y) : 0;
            if ((hot > .12 || lift > .3) !== !!pass) continue;
            if (near) {
              const dx = x - near.x, dy = y - near.y, d = Math.hypot(dx, dy) || 1, push = 26 * Math.max(0, 1 - d / 150) ** 2;
              x += dx / d * push; y += dy / d * push;
            }
            const r = m.s * m.q * (base + big * (.68 + .32 * hot) * m.k + lift * 3);
            if (r > .15) dot(g, x, y, r);
          }
          g.fillStyle = pass ? C.accent : C.mark;
          g.fill();
        }
      },
    },

    // Linien: Zweige verlassen ihre Zeile, sammeln Commits und kehren zurück.
    branches: {
      init(f) {
        clock(f);
        f.row = f.gap < 20 ? f.gap * 2 : f.gap;
        f.top0 = f.oy % f.row;
        f.rows = Math.floor(f.h / f.row);
        f.list = [];
        f.make = p => {
          const span = 1 + (rand(0, 2) | 0), len = rand(9, 20) * GAP;
          const b = { y: f.top0 + rand(2, f.rows - 4) * f.row, x: rand(0, Math.max(1, Math.floor((f.w - len) / GAP))) * GAP, len, to: (rand(0, 1) ? 1 : -1) * span * f.row, p, k: 1, hot: rand(0, 2) === 0 };
          b.n = Math.floor(len / 96);
          f.list.push(b);
          return b;
        };
        if (!moving) for (let i = 0; i < f.w / 64; i++) f.make(1);
      },
      start(f) {
        f.run_clock();
        const grow = () => {
          if (f.dead) return;
          const b = f.make(0);
          animate(b, { p: 1, duration: b.len * 6, ease: 'inOut(2)', onComplete: () => animate(b, { k: 0, duration: 1400, delay: 1800, ease: 'linear', onComplete: () => { f.list.splice(f.list.indexOf(b), 1); grow(); } }) });
        };
        for (let i = 0; i < f.w / 64; i++) createTimer({ duration: 1 + i * 170, onComplete: grow });
      },
      draw(f, g) {
        g.lineWidth = 1; g.strokeStyle = C.line; g.beginPath();
        for (let r = 1; r < f.rows; r++) f.run(0, f.w, f.top0 + r * f.row, (a, b, y) => { g.moveTo(a, y); g.lineTo(b, y); });
        g.stroke();
        for (const b of f.list) {
          const bend = Math.abs(b.to), end = b.x + b.len * b.p, y = b.y + .5;
          const at = x => { const i = x - b.x, o = b.len - i; return y + b.to * Math.min(1, i / bend, o / bend); };
          g.globalAlpha = b.k; g.lineWidth = 2; g.strokeStyle = g.fillStyle = b.hot ? C.accent : C.mark;
          g.beginPath();
          let on = false;
          for (let x = b.x; x <= end; x += 4) {
            const v = at(x);
            if (f.quiet(x, v) < .6) { on = false; continue; }
            on ? g.lineTo(x, v) : g.moveTo(x, v); on = true;
          }
          g.stroke();
          for (let i = 0; i <= b.n; i++) {
            const x = b.x + bend + (b.len - 2 * bend) * (b.n ? i / b.n : .5);
            if (x > end || f.quiet(x, at(x)) < .9) continue;
            const r = 5 * smooth(0, 26, end - x);
            g.beginPath(); dot(g, x, at(x), r);
            g.fillStyle = i === b.n ? g.strokeStyle : C.canvas; g.fill(); g.stroke();
          }
          g.globalAlpha = 1;
        }
        // Die Ziffern: kurze Zeilen, dick gezogen.
        f.tick();
        g.beginPath();
        for (const d of f.digits) if (d.t > .02) { const l = f.gap * .44 * d.t; g.moveTo(d.x - l, d.y); g.lineTo(d.x + l, d.y); }
        g.lineWidth = f.gap * .34; g.strokeStyle = C.accent; g.stroke();
      },
    },

    // Raster: Zellen füllen sich Zeile für Zeile, unten steht die Summe.
    cells: {
      init(f) {
        clock(f);
        f.size = f.gap < 20 ? f.gap * 3 : f.gap; f.list = [];
        f.x0 = (f.ox - f.gap / 2) % f.size; f.y0 = (f.oy - f.gap / 2) % f.size;
        f.nx = Math.floor((f.w - f.x0) / f.size); f.ny = Math.floor((f.h - f.y0) / f.size);
        f.make = s => {
          const w = 2 + rand(0, 3), h = 3 + rand(0, 2), x = rand(0, Math.max(0, f.nx - w)), y = rand(0, Math.max(0, f.ny - h));
          const t = { w, h, cells: [] };
          for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) t.cells.push({ x: x + i, y: y + j, s, sum: j === h - 1 && i === w - 1, a: rand(.25, .9, 2) });
          f.list.push(t);
          return t;
        };
        if (!moving) for (let i = 0; i < f.w / 95; i++) f.make(1);
      },
      start(f) {
        f.run_clock();
        const fill = () => {
          if (f.dead) return;
          const t = f.make(0), order = stagger(90, { grid: [t.w, t.h], from: 'first' });
          animate(t.cells, { s: 1, duration: 420, ease: 'out(3)', delay: order, onComplete: () => animate(t.cells, { s: 0, duration: 420, ease: 'in(3)', delay: stagger(60, { grid: [t.w, t.h], from: 'first', start: 1500 }), onComplete: () => { f.list.splice(f.list.indexOf(t), 1); fill(); } }) });
        };
        for (let i = 0; i < f.w / 95; i++) createTimer({ duration: 1 + i * 240, onComplete: fill });
      },
      draw(f, g) {
        const z = f.size;
        g.lineWidth = 1; g.strokeStyle = C.line; g.beginPath();
        for (let y = 0; y <= f.ny; y++) f.run(0, f.w, f.y0 + y * z, (a, b, v) => { g.moveTo(a, v); g.lineTo(b, v); });
        for (let x = 0; x <= f.nx; x++) f.run(0, f.h, f.x0 + x * z, (a, b, v) => { g.moveTo(v, a); g.lineTo(v, b); }, true);
        g.stroke();
        for (const t of f.list) for (const c of t.cells) {
          const x = f.x0 + c.x * z + z / 2, y = f.y0 + c.y * z + z / 2, q = f.quiet(x, y, 26);
          if (q < .5 || !c.s || (x > f.keep[0] && x < f.keep[2] && y > f.keep[1] && y < f.keep[3])) continue;
          const r = (z / 2 - 1) * c.s;
          g.globalAlpha = c.sum ? 1 : c.a * .55;
          g.fillStyle = c.sum ? C.accent : C.mark;
          g.fillRect(x - r, y - r, r * 2, r * 2);
        }
        g.globalAlpha = 1;
        f.tick();
        g.fillStyle = C.accent;
        for (const d of f.digits) if (d.t > .02) { const r = (f.gap / 2 - 1) * d.t; g.fillRect(d.x - r, d.y - r, r * 2, r * 2); }
      },
    },

    // Kreuze: Eine Drehung wandert vom Ordner durch alle Einträge darunter.
    crosses: {
      init(f) { clock(f); f.marks = f.lattice(f.gap, f.ox, f.oy).map(m => ({ ...m, a: 0, k: 0, i: f.cell(m) })); if (!moving) for (const m of f.marks) { m.k = 1 - smooth(60, 420, Math.hypot(m.x - f.w * .12, m.y - 40)); m.a = m.k * 45; } },
      start(f) {
        f.run_clock();
        const grid = [f.cols, Math.ceil(f.marks.length / f.cols)];
        const turn = () => {
          if (f.dead) return;
          const delay = stagger(46, { grid, from: rand(0, f.cols - 1) });
          animate(f.marks, { a: '+=90', duration: 1100, ease: 'inOut(3)', delay });
          animate(f.marks, { k: [{ to: 1, duration: 420, ease: 'out(2)' }, { to: 0, duration: 900, ease: 'linear' }], delay, onComplete: turn });
        };
        turn();
      },
      draw(f, g) {
        f.tick();
        g.lineWidth = f.gap * .2;
        g.strokeStyle = C.accent; g.beginPath();
        for (const m of f.marks) if (m.i >= 0) { const t = f.digits[m.i].t; if (t > .02) plus(g, m.x, m.y, f.gap * .44 * t, m.a * Math.PI / 180); }
        g.stroke();
        const small = Math.min(4, f.gap * .2);
        g.lineWidth = 1.5;
        for (const pass of [0, 1]) {
          g.beginPath();
          for (const m of f.marks) if (!(m.i >= 0 && f.digits[m.i].t > .5) && (m.k > .35) === !!pass && m.q > .1) plus(g, m.x, m.y, m.q * small * (1 + 1.25 * m.k), m.a * Math.PI / 180);
          g.globalAlpha = pass ? 1 : .6; g.strokeStyle = pass ? C.accent : C.mark; g.stroke();
        }
        g.globalAlpha = 1;
      },
    },

    // Tasten: Jeder Anschlag schickt eine Welle durch die Punkte.
    keys: {
      init(f) { waves(f); clock(f); f.marks = f.lattice(f.gap / 2, f.ox, f.oy); if (!moving) f.waves.push({ x: f.w * .5, y: f.h * .5, r: 220, k: .9 }); },
      start(f) {
        f.run_clock();
        const tap = () => { if (f.dead) return; if (f.seen) f.wave(rand(0, f.w), rand(0, f.h), 420, 2200); createTimer({ duration: 1500, onComplete: tap }); };
        tap();
        f.onkey = e => { if (!e.repeat && f.seen && moving) f.wave(rand(f.w * .1, f.w * .9), rand(f.h * .1, f.h * .9), 900, 1700); };
        addEventListener('keydown', f.onkey);
      },
      stop(f) { removeEventListener('keydown', f.onkey); },
      draw(f, g) {
        for (const pass of [0, 1]) {
          g.beginPath();
          for (const m of f.marks) {
            const v = f.lift(m.x, m.y);
            if ((v > .25) !== !!pass || m.q < .1) continue;
            const r = m.q * (1.3 + Math.min(5.5, f.gap * .2) * v);
            if (pass) g.rect(m.x - r, m.y - r, r * 2, r * 2); else dot(g, m.x, m.y, r);
          }
          g.fillStyle = pass ? C.accent : C.mark; g.fill();
        }
        f.tick();
        g.beginPath();
        for (const d of f.digits) if (d.t > .02) dot(g, d.x, d.y, f.gap * (.4 + .14 * f.lift(d.x, d.y)) * d.t);
        g.fillStyle = C.accent; g.fill();
      },
    },

    // Themes: Jede Wahl schickt das nächste Muster als Welle über den Abschnitt.
    morph: {
      init(f) { f.marks = f.lattice(26); f.now = 0; f.next = 0; f.front = { x: f.w * .1, y: f.h * .5, r: 0 }; },
      start(f) {
        f.change = (x, y) => {
          f.now = f.next; f.next = (f.next + 1) % 4;
          f.front = { x, y, r: 0 };
          animate(f.front, { r: Math.hypot(f.w, f.h), duration: 1700, ease: 'inOut(2)', onComplete: () => { f.now = f.next; } });
        };
        const again = () => { if (f.dead) return; if (f.seen && f.now === f.next) f.change(rand(0, f.w), rand(0, f.h)); createTimer({ duration: 5200, onComplete: again }); };
        createTimer({ duration: 1200, onComplete: again });
      },
      draw(f, g) {
        const one = (m, k, r) => k === 0 ? dot(g, m.x, m.y, r * .55) : k === 1 ? plus(g, m.x, m.y, r * 1.2, 0) : k === 2 ? g.rect(m.x - r, m.y - r, r * 2, r * 2) : (g.moveTo(m.x - r * 1.9, m.y), g.lineTo(m.x + r * 1.9, m.y));
        g.lineWidth = 1.5;
        for (const pass of [0, 1]) {
          g.beginPath();
          for (const m of f.marks) {
            if (m.q < .1) continue;
            const d = f.now === f.next ? 999 : f.front.r - Math.hypot(m.x - f.front.x, m.y - f.front.y);
            const edge = f.now === f.next ? 0 : Math.max(0, 1 - Math.abs(d) / 70);
            if ((edge > .2) === !!pass) one(m, d > 0 ? f.next : f.now, m.q * (4 + 6 * edge));
          }
          g.strokeStyle = pass ? C.accent : C.mark; g.globalAlpha = pass ? 1 : .7; g.stroke();
        }
        g.globalAlpha = 1;
      },
    },

    // Jahr: ein Punkt je Tag, die farbigen Tage erzählen reihum ihre Geschichte.
    year: {
      init(f) {
        const box = f.el.querySelector('.year').getBoundingClientRect(), wide = f.w > 640;
        f.wide = wide; f.box = [box.left - f.left, box.top - f.top];
        f.gap = box.width / (wide ? 33 : 16);
        const tales = new Map([...f.el.querySelectorAll('[data-day]')].map(li => [li.dataset.day, li.textContent]));
        const two = n => String(n).padStart(2, '0');
        f.marks = [];
        let n = 0;
        for (let m = 0; m < 12; m++) for (let d = 1; d <= new Date(2026, m + 1, 0).getDate(); d++, n++) {
          const i = wide ? d + 1 : n % 16, j = wide ? m : n / 16 | 0;
          // Fester Zufall: Das Jahr sieht bei jedem Besuch gleich aus.
          const noise = Math.abs(Math.sin(n * 12.9898) * 43758.5453) % 1, tide = .5 + .5 * Math.sin(n / 17) * Math.cos(n / 41);
          f.marks.push({ x: f.box[0] + (i + .5) * f.gap, y: f.box[1] + (j + .5) * f.gap, k: noise < .22 ? 0 : noise * tide, tale: tales.get(`${two(m + 1)}-${two(d)}`), date: new Date(2026, m, d), s: moving && !f.field.told ? 0 : 1 });
        }
        f.tales = f.marks.filter(m => m.tale);
        const lang = root.lang === 'en' ? 'en-GB' : 'de', said = f.el.querySelector('.told');
        f.months = f.tales.map(m => m.date.toLocaleDateString(lang, { month: 'short' }).replace('.', ''));
        f.ring = { r: 1 };
        f.tell = m => {
          if (f.now === m) return;
          f.now = m; f.field.tale = m.tale;
          const b = document.createElement('b');
          b.textContent = m.date.toLocaleDateString(lang, { day: 'numeric', month: 'long' });
          said.replaceChildren(b, m.tale);
          if (moving) animate(f.ring, { r: [0, 1], duration: 700, ease: 'out(4)' }); else paint(f.field);
        };
        f.tell(f.tales.find(m => m.tale === f.field.tale) || f.tales[3]);
      },
      start(f) {
        animate(f.marks, { s: 1, duration: 700, ease: 'outBack(2)', delay: stagger(5), onComplete: () => { f.field.told = true; } });
        const next = () => { if (f.dead) return; if (f.seen && !f.held) f.tell(f.tales[(f.tales.indexOf(f.now) + 1) % f.tales.length]); createTimer({ duration: 2800, onComplete: next }); };
        createTimer({ duration: 4200, onComplete: next });
      },
      draw(f, g) {
        const big = f.gap * .44;
        for (const pass of [0, 1]) {
          g.beginPath();
          for (const m of f.marks) if (!!m.tale === !!pass) { const r = m.s * (pass ? big * .8 : f.gap * .07 + big * .9 * m.k); if (r > 0) dot(g, m.x, m.y, r); }
          g.fillStyle = pass ? C.accent : C.mark; g.fill();
        }
        g.beginPath(); dot(g, f.now.x, f.now.y, big * (.8 + .75 * f.ring.r));
        g.lineWidth = 2; g.strokeStyle = C.accent; g.stroke();
        if (f.wide) {
          g.fillStyle = C.label; g.font = `${Math.min(15, f.gap * .5)}px "Geist Mono", monospace`; g.textBaseline = 'middle';
          f.months.forEach((t, j) => g.fillText(t, f.box[0], f.box[1] + (j + .5) * f.gap));
        }
      },
    },

    // Zeilen: Unlesbar abstrakter Text schreibt sich in die Fläche.
    text: {
      init(f) {
        f.marks = [];
        for (let y = GAP; y < f.h; y += GAP) {
          if (rand(0, 5) === 0) continue;
          let x = GAP;
          const stop = f.w * rand(.35, .98, 2);
          while (x < stop) { const l = rand(1, 7) * 11; f.marks.push({ x, y, l, s: moving ? 0 : 1, hot: rand(0, 22) === 0 }); x += l + 12; }
        }
      },
      start(f) {
        const write = () => {
          if (f.dead) return;
          animate(f.marks, { s: 1, duration: 260, ease: 'out(2)', delay: stagger(16), onComplete: () => animate(f.marks, { s: 0, duration: 260, ease: 'in(2)', delay: stagger(7, { start: 2600 }), onComplete: write }) });
        };
        write();
      },
      draw(f, g) {
        for (const pass of [0, 1]) {
          g.beginPath();
          for (const m of f.marks) if (m.hot === !!pass && m.s) { const l = m.l * m.s; if (f.quiet(m.x, m.y) > .8 && f.quiet(m.x + l, m.y) > .8 && f.quiet(m.x + l / 2, m.y) > .8) g.rect(m.x, m.y - 2, l, 4); }
          g.fillStyle = pass ? C.accent : C.line; g.fill();
        }
      },
    },

    // Ankunft: Alle Punkte laufen auf den letzten Commit zu.
    arrive: {
      init(f) {
        const x = f.w + 1, y = f.h;
        f.marks = f.lattice(18).map(m => { const d = Math.hypot(m.x - x, m.y - y); return { ...m, d, k: 1 - smooth(60, Math.max(520, f.w * .62), d) }; });
        f.flow = { t: 0 };
      },
      start(f) { animate(f.flow, { t: 1, duration: 2600, ease: 'linear', loop: true }); },
      draw(f, g) {
        for (const pass of [0, 1]) {
          g.beginPath();
          for (const m of f.marks) {
            const v = (Math.sin((m.d / 210 + f.flow.t) * TAU) + 1) / 2, hot = v > .93 && m.k > .12;
            if (hot !== !!pass) continue;
            const r = m.q * (1 + m.k * (2.2 + 5 * v));
            if (r > .2) dot(g, m.x, m.y, r);
          }
          g.fillStyle = pass ? C.accent : C.mark; g.fill();
        }
      },
    },
  };

  // ------------------------------------------------------------------ Flächen

  const fields = [...document.querySelectorAll('[data-pattern]')].map(el => {
    const canvas = document.createElement('canvas');
    canvas.className = 'pattern';
    canvas.setAttribute('aria-hidden', 'true');
    el.prepend(canvas);
    return { el, canvas, kind: kinds[el.dataset.pattern], seen: false };
  });

  const setup = f => {
    if (f.live) { f.live.dead = true; f.kind.stop?.(f.live); utils.remove([...(f.live.marks || []), ...(f.live.list || [])]); }
    const box = f.el.getBoundingClientRect(), w = f.el.clientWidth, h = f.el.clientHeight, dpr = Math.min(2, devicePixelRatio);
    const left = box.left + f.el.clientLeft, top = box.top + f.el.clientTop;
    f.canvas.width = w * dpr; f.canvas.height = h * dpr;
    // Text bekommt Luft: Die Zeichen des Musters weichen ihm aus.
    const rects = [];
    for (const t of f.el.querySelectorAll('h1,h2,h3,p,dl,.btn')) {
      const range = document.createRange(); range.selectNodeContents(t);
      const r = t.matches('dl,.btn') ? t.getBoundingClientRect() : range.getBoundingClientRect();
      if (r.width) rects.push([r.left - left, r.top - top, r.right - left, r.bottom - top]);
    }
    // Linien und Zweige lassen auch der Uhr Platz, die sie selbst schreiben.
    if (f.el.dataset.pattern === 'branches' || f.el.dataset.pattern === 'cells') { const r = f.el.querySelector('.clock').getBoundingClientRect(); if (f.el.dataset.pattern === 'branches') rects.push([r.left - left, r.top - top, r.right - left, r.bottom - top]); else { const air = r.width / 25; f.keep = [r.left - left - air, r.top - top - air, r.right - left + air, r.bottom - top + air]; } }
    const solid = [...f.el.querySelectorAll('.shot,.list,pre,.window')].map(e => e.getBoundingClientRect()).filter(r => r.width).map(r => [r.left - left, r.top - top, r.right - left, r.bottom - top]);
    const live = f.live = {
      el: f.el, field: f, w, h, left, top, mouse: null, seen: f.seen, dead: false, keep: f.keep,
      quiet(x, y, air = 14) {
        let q = 1;
        for (const [a, b, c, d] of rects) {
          const dx = Math.max(a - x, 0, x - c), dy = Math.max(b - y, 0, y - d);
          if (dx < 60 && dy < 60) q = Math.min(q, smooth(air, air + 30, Math.hypot(dx, dy)));
        }
        return q;
      },
      /** Punktraster, auf Wunsch so verschoben, dass ein Punkt auf (ax, ay) liegt. */
      lattice(gap, ax = 0, ay = 0) {
        const cols = Math.ceil(w / gap) + 1, rows = Math.ceil(h / gap) + 1, out = [];
        ax %= gap; ay %= gap;
        live.cols = cols;
        for (let j = 0; j < rows; j++) for (let i = 0; i < cols; i++) {
          const x = ax + i * gap, y = ay + j * gap;
          const hid = solid.some(([a, b, c, d]) => x > a + 12 && x < c - 12 && y > b + 12 && y < d - 12);
          out.push({ x, y, q: hid ? 0 : live.quiet(x, y) });
        }
        return out;
      },
      /** Zerlegt eine Linie in die Stücke, die keinen Text berühren. */
      run(from, to, at, cb, upright) {
        const key = `${upright}${at}`;
        const cache = live.runs ||= new Map();
        if (!cache.has(key)) {
          const parts = []; let a = null;
          for (let v = from; v <= to; v += 6) {
            const free = (upright ? live.quiet(at, v) : live.quiet(v, at)) > .5;
            if (free && a === null) a = v;
            if ((!free || v + 6 > to) && a !== null) { parts.push([a, free ? to : v]); a = null; }
          }
          cache.set(key, parts);
        }
        for (const [a, b] of cache.get(key)) cb(a, b, at);
      },
    };
    f.g = f.canvas.getContext('2d');
    f.g.setTransform(dpr, 0, 0, dpr, 0, 0);
    f.kind.init(live);
    if (moving && f.seen) { f.started = true; f.kind.start(live); } else f.started = false;
    paint(f);
  };
  const paint = f => { C = f.C; f.g.clearRect(0, 0, f.live.w, f.live.h); f.kind.draw(f.live, f.g); };

  colors();
  const watch = new IntersectionObserver(list => {
    for (const e of list) {
      const f = fields.find(x => x.el === e.target);
      f.seen = e.isIntersecting;
      if (f.live) f.live.seen = f.seen;
      if (f.seen && moving && f.live && !f.started) { f.started = true; f.kind.start(f.live); }
    }
  }, { rootMargin: '80px' });

  const all = () => { for (const f of fields) setup(f); };
  createTimer({ onUpdate: () => { for (const f of fields) if (f.seen && f.live) paint(f); } });

  // ------------------------------------------------------------------ S-Pfad mit Commit

  const NS = 'http://www.w3.org/2000/svg';
  const rail = document.createElementNS(NS, 'svg');
  rail.setAttribute('class', 'rail'); rail.setAttribute('aria-hidden', 'true');
  rail.innerHTML = '<path fill="none"/><circle r="7"/>';
  main.append(rail);
  const [trace, commit] = rail.children, pos = { v: 0 };
  let stops = [];
  const measure = () => {
    const m = main.getBoundingClientRect(), secs = [...main.querySelectorAll('section')];
    rail.setAttribute('width', m.width); rail.setAttribute('height', m.height);
    let len = 0, d = '', px, py; stops = [];
    secs.forEach((s, i) => {
      const r = s.getBoundingClientRect(), x = (i % 2 ? r.right - 1.5 : r.left + 1.5) - m.left;
      const y0 = i ? r.top - m.top - 1.5 : r.top - m.top - 9, y1 = r.bottom - m.top - (i < secs.length - 1 ? 1.5 : 0);
      if (i) { len += Math.abs(x - px); stops.push([y0 + 90, len]); d += `H${x}`; } else { d = `M${x} ${y0}`; stops.push([y0, 0]); }
      len += y1 - y0; d += `V${y1}`;
      // Die Querstrecke liegt in einem Fenster von 180 px um die Abschnittsgrenze.
      stops.push([i < secs.length - 1 ? y1 - 90 : y1, i < secs.length - 1 ? len - 90 : len]);
      if (i) stops[stops.length - 2][1] += 90;
      px = x; py = y1;
    });
    trace.setAttribute('d', d);
    pos.total = len;
    place();
  };
  const place = () => {
    trace.setAttribute('stroke-dasharray', `${pos.v} ${pos.total + 10}`);
    const p = trace.getPointAtLength(pos.v);
    commit.setAttribute('cx', p.x); commit.setAttribute('cy', p.y);
  };
  const follow = () => {
    const atEnd = scrollY + innerHeight > root.scrollHeight - 4;
    const y = atEnd ? 1e9 : innerHeight * .55 + scrollY - (main.getBoundingClientRect().top + scrollY) - (scrollY < 40 ? innerHeight * .5 : 0);
    let v = 0;
    for (let i = 1; i < stops.length; i++) {
      const [a, la] = stops[i - 1], [b, lb] = stops[i];
      if (y >= b) v = lb; else { if (y > a) v = la + (lb - la) * (y - a) / (b - a); break; }
    }
    if (moving) animate(pos, { v, duration: 600, ease: 'out(3)', onUpdate: place }); else { pos.v = v; place(); }
  };

  // ------------------------------------------------------------------ Bedienung

  const hero = fields[0];
  hero.el.addEventListener('pointermove', e => { if (e.pointerType === 'mouse' && moving) hero.live.mouse = { x: e.clientX - hero.canvas.getBoundingClientRect().left, y: e.clientY - hero.canvas.getBoundingClientRect().top }; });
  hero.el.addEventListener('pointerleave', () => { hero.live.mouse = null; });
  hero.el.addEventListener('click', e => { if (moving) { const r = hero.canvas.getBoundingClientRect(); hero.live.wave(e.clientX - r.left, e.clientY - r.top, 760, 1500); } });

  // Jahr: Der nächste farbige Tag zum Zeiger erzählt.
  const year = fields.find(f => f.el.dataset.pattern === 'year'), days = year.el.querySelector('.year');
  const point = e => {
    const r = year.canvas.getBoundingClientRect(), x = e.clientX - r.left, y = e.clientY - r.top, f = year.live;
    f.held = true;
    f.tell(f.tales.reduce((a, m) => Math.hypot(m.x - x, m.y - y) < Math.hypot(a.x - x, a.y - y) ? m : a));
  };
  days.addEventListener('pointermove', point);
  days.addEventListener('pointerdown', point);
  days.addEventListener('pointerleave', () => { year.live.held = false; });

  const theme = fields.find(f => f.el.dataset.pattern === 'morph');
  theme.el.querySelector('.list').addEventListener('click', e => {
    const b = e.target.closest('button');
    if (!b || !moving) return;
    const r = theme.canvas.getBoundingClientRect(), q = b.getBoundingClientRect();
    theme.live.change?.(q.right - r.left, q.top + q.height / 2 - r.top);
  });

  const toggle = document.getElementById('motion');
  const label = () => { toggle.setAttribute('aria-pressed', !moving); root.dataset.motion = moving ? 'on' : 'off'; };
  toggle.hidden = false;
  toggle.addEventListener('click', () => { moving = !moving; store.set(moving ? 'on' : 'off'); label(); all(); follow(); });
  label();

  new MutationObserver(() => { colors(); if (!moving) for (const f of fields) paint(f); }).observe(root, { attributes: true, attributeFilter: ['data-theme', 'style'] });
  matchMedia('(prefers-color-scheme:dark)').addEventListener('change', () => { colors(); for (const f of fields) paint(f); });

  let width = 0, height = 0, wait;
  const size = new ResizeObserver(() => {
    clearTimeout(wait);
    wait = setTimeout(() => {
      if (main.clientWidth === width && Math.abs(main.clientHeight - height) < 2) return;
      width = main.clientWidth; height = main.clientHeight;
      measure(); follow(); all();
    }, 120);
  });
  addEventListener('scroll', follow, { passive: true });
  document.fonts.ready.then(() => {
    width = main.clientWidth; height = main.clientHeight;
    all(); measure(); follow();
    for (const f of fields) watch.observe(f.el);
    size.observe(main);
  });
}
