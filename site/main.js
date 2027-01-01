// Koma, la landing. Sin dependencias: una cámara que recorre una página de manga con el scroll.
{
const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
const root = document.documentElement;
const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v)), mix = (a, b, t) => a + (b - a) * t;
const ease = t => t * t * t * (t * (t * 6 - 15) + 10), span = (t, a, b) => clamp((t - a) / (b - a));
const store = { get: k => { try { return localStorage.getItem(k) } catch { return null } }, set: (k, v) => { try { localStorage.setItem(k, v) } catch { } } };
const EN = Object.fromEntries($$('[data-t]').map(e => [e.dataset.t, e.innerHTML]));
let lang = store.get('koma-lang') || (/^es/i.test(navigator.language) ? 'es' : 'en'), ui = UI[lang];

/* ---------- Contenido de las viñetas ---------- */
const COVERS = ['orbita', 'torre', 'cuaderno', 'cartografos', 'ceniza', 'faro', 'jardin', 'cocina', 'papel'];
const KEEP = [['Órbita baja', 44], ['La torre de sal', 29], ['El cuaderno del farero', 61]];
const slot = k => `<div class="slot"><img alt="" src="art/tapa-${k}.webp" width="400" height="600"></div>`;
$('#keep').innerHTML = KEEP.map(([t, v], i) => `<div class="kc">${slot(COVERS[i])}<div class="meta"><b>${t}</b><div class="pr" style="--v:${v}%"></div><span class="go"></span></div></div>`).join('');
$('#grid').innerHTML = COVERS.slice(3).map(slot).join('');
// De dónde viene volando cada tapa: x (% del ancho), y (% del alto), giro, escala.
const FLY = [[-52, 4, -24, 2.5], [-38, 52, 15, 2.2], [8, -46, 20, 2], [-64, -38, -14, 2.3], [-44, -52, 9, 2], [16, 44, -18, 2.1], [-20, 38, 26, 1.8], [22, -30, 12, 2.2], [26, 16, -28, 2.4]];

const STRIP = ['t1', 't2', 't3', 't4', 't5', 't6', 't7', 't8'], RATIO = [900, 820, 520, 980, 1500, 360, 1060, 900], FLOOR = [[36, 16, 90], [30, 14, 84], [14, 84, 120], [140, 28, 74], [58, 42, 150], [40, 120, 160], [24, 120, 112], [176, 84, 48]];
const LOCAL = new Set(['t1', 't2', 't6', 't8', 'p5', 'p6', 'c6', 'c6i']);
const art = k => `art/${k}${LOCAL.has(k) ? '-' + lang : ''}.webp`;
$('#reel').innerHTML = STRIP.map((k, i) => `<img alt="" data-art="${k}" width="720" height="${RATIO[i]}">`).join('');
$('#segs').innerHTML = STRIP.map(() => '<i></i>').join('');

// Viñetas de las dos páginas, en orden de lectura (coordenadas del dibujo, 720 x 1080).
const P5 = [[[30, 30], [690, 30], [690, 372], [30, 412]], [[368, 400], [690, 388], [690, 690], [318, 690]], [[30, 428], [352, 408], [302, 690], [30, 690]], [[30, 708], [690, 708], [690, 1040], [30, 1040]]];
const P6 = [[[330, 30], [690, 30], [690, 330], [376, 356]], [[30, 30], [312, 30], [358, 358], [30, 384]], [[30, 402], [690, 348], [690, 742], [30, 742]], [[430, 760], [690, 760], [690, 1040], [392, 1040]], [[30, 760], [410, 760], [372, 1040], [30, 1040]]];
const page = (k, v) => `<div class="pg"><img alt="" data-art="${k}" width="960" height="1440"><svg viewBox="0 0 720 1080">${v.map(p => `<polygon class="veil" points="${p}"/>`).join('')}${v.map(p => `<polygon class="edge" points="${p}"/>`).join('')}</svg></div>`;
$('#spread').innerHTML = page('p5', P5) + page('p6', P6) + '<svg class="cursor" viewBox="11 3 11 18"><path class="tri" d="M11.1 12L22 3.15V20.85z"/></svg>';
const center = p => [p.reduce((a, q) => a + q[0], 0) / 4, p.reduce((a, q) => a + q[1], 0) / 4];
const STOPS = [...P5.map(center).map(([x, y]) => [.5 + x / 1440, y / 1080]), ...P6.map(center).map(([x, y]) => [x / 1440, y / 1080])];

{ // rayos del fondo de la última viñeta
  let d = '';
  for (let i = 0; i < 64; i++) { const a = i / 64 * 6.2832, w = .012 + (i * 7 % 5) * .005, r = 300 + (i * 37 % 90), p = (q, l) => `${(300 + Math.cos(q) * l).toFixed(0)} ${(Math.sin(q) * l).toFixed(0)}`; d += `M${p(a, r)}L${p(a - w, 1600)}L${p(a + w, 1600)}Z`; }
  $('#burst').innerHTML = `<path d="${d}"/>`;
}

/* ---------- Portada: dibujos por capas ---------- */
const EYE = `<svg class="full eye" viewBox="0 0 1100 640"><g transform="translate(560 330) scale(1.55) rotate(-4)"><clipPath id="ey"><path d="M-196 24C-150 -58 -70 -104 20 -100C104 -96 168 -46 196 10C160 52 100 82 20 84C-70 86 -140 60 -196 24Z"/></clipPath><radialGradient id="ir" cy=".62"><stop offset="0" stop-color="#d6fbff"/><stop offset=".55" stop-color="#16b8d8"/><stop offset="1" stop-color="#0d0628"/></radialGradient><g clip-path="url(#ey)"><rect x="-220" y="-130" width="440" height="240" fill="#fff"/><g id="iris"><ellipse cx="8" cy="-6" rx="82" ry="94" fill="#0d0628"/><ellipse cx="8" cy="-6" rx="76" ry="88" fill="url(#ir)"/><ellipse cx="8" cy="-6" rx="52" ry="60" fill="none" stroke="#d6fbff" stroke-width="36" stroke-dasharray="2.4 6.4" opacity=".55"/><ellipse cx="8" cy="-8" rx="32" ry="40" fill="#0d0628"/><ellipse cx="36" cy="-46" rx="24" ry="20" fill="#fff"/><circle cx="-26" cy="40" r="10" fill="#fff"/></g></g><path fill="#0d0628" d="M-216 40C-180 -44 -84 -122 20 -118C116 -114 184 -56 214 18C232 22 246 16 258 6C250 34 226 44 204 34C168 -28 106 -78 20 -82C-74 -86 -146 -30 -196 34C-204 44 -212 48 -216 40ZM-150 -50L-176 -86L-128 -70ZM-108 -82L-122 -122L-84 -98ZM140 -66L170 -108L166 -48ZM176 -34L218 -62L194 -10ZM96 -92L112 -132L124 -80ZM-120 78C-50 108 70 112 150 72C80 100 -40 98 -120 78ZM-206 -110C-110 -196 70 -206 224 -108C84 -168 -90 -164 -206 -110Z"/></g></svg>`;
const full = (k, d) => `<img class="full" data-d="${d}" alt="" data-art="${k}">`;
const box = (x, y, w, W, H, r) => `left:${x / W * 100}%;top:${y / H * 100}%;width:${w / W * 100}%;aspect-ratio:${r}`;
// nombre: [ancho, alto, foco x, foco y, capas]
const SCENES = {
  faro: [1100, 720, 680, 330, full('faro-bg', .3) + `<svg class="full beam" viewBox="0 0 1100 720"><linearGradient id="be" x1="1" x2="0"><stop stop-color="#fff1b0" stop-opacity=".95"/><stop offset="1" stop-color="#ffe08a" stop-opacity="0"/></linearGradient><linearGradient id="bf"><stop stop-color="#fff1b0" stop-opacity=".8"/><stop offset="1" stop-color="#ffe08a" stop-opacity="0"/></linearGradient><path fill="url(#be)" d="M690 265L-60 60V400Z"/><path fill="url(#bf)" d="M690 265L1250 130V390Z"/></svg>` + full('faro-fg', .9)],
  ojo: [1100, 640, 560, 330, full('ojo-bg', .3) + EYE],
  p6: [960, 1440, 500, 800, full('p6', .5)],
  cocina: [600, 700, 300, 330, full('cocina', .5) + `<i class="glow" style="${box(-30, 150, 200, 600, 700, 1)};background:radial-gradient(#ffb347,transparent 68%)"></i><i class="glow" style="${box(430, 150, 200, 600, 700, 1)};background:radial-gradient(#ffb347,transparent 68%);animation-delay:-2s"></i>`],
  viento: [1100, 760, 400, 350, full('viento-bg', .3) + `<div data-d="1.3" style="${box(320, 130, 130, 1100, 760, '190/560')}"><img class="full kite" alt="" data-art="kite1"></div><div data-d="1" style="${box(820, 210, 92, 1100, 760, '190/560')}"><img class="full kite" style="animation-delay:-2s" alt="" data-art="kite2"></div>`],
  ceniza: [600, 590, 300, 260, full('ceniza', .5)],
  p5: [960, 1440, 540, 1110, full('p5', .5)],
  orbita: [900, 1000, 600, 560, `<img class="full" style="scale:-1 1" data-d=".3" alt="" data-art="orbita-bg">` + `<div data-d="1.5" style="${box(500, 420, 300, 900, 1000, '300/330')}"><img class="full astro" alt="" data-art="astro"></div>`],
  torre: [400, 600, 200, 250, full('tapa-torre', .5)],
  papel: [400, 600, 200, 330, full('tapa-papel', .5)],
  jardin: [600, 590, 320, 250, full('jardin', .5) + `<i class="glow" style="${box(222, 280, 200, 600, 590, 1)};background:radial-gradient(#fff6c0,transparent 66%)"></i>`],
};
// Viñetas de la portada en fracciones de la pantalla. B = se apoya en el borde de abajo de la fila.
const X0 = -.43, X1 = 1.43, TOP = -.05, B = 9;
const MOSAIC = {
  land: { title: [[.212, .2], [.778, .155], [.803, .815], [.196, .865]], tiles: [
    ['faro', [X0, TOP], [.19, TOP], [.212, .2], [X0, .27]], ['ojo', [.19, TOP], [.51, TOP], [.49, .178], [.212, .2]], ['p6', [.51, TOP], [.82, TOP], [.778, .155], [.49, .178]],
    ['cocina', [.82, TOP], [1.15, TOP], [1.13, .4505], [.789, .47], [.778, .155]], ['papel', [1.15, TOP], [X1, TOP], [X1, .4333], [1.13, .4505]], ['viento', [.789, .47], [X1, .4333], [X1, B], [.84, B], [.803, .815]], ['ceniza', [.803, .815], [.84, B], [.5, B], [.515, .838]],
    ['p5', [.515, .838], [.5, B], [.165, B], [.196, .865]], ['orbita', [.196, .865], [.165, B], [X0, B], [X0, .59], [.204, .53]], ['jardin', [.204, .53], [-.14, .5626], [-.12, .2358], [.212, .2]], ['torre', [-.14, .5626], [X0, .59], [X0, .27], [-.12, .2358]]] },
  port: { title: [[.035, .265], [.965, .235], [.965, .775], [.035, .8]], tiles: [
    ['faro', [X0, TOP], [.52, TOP], [.455, .252], [.035, .265], [X0, .28]], ['ojo', [.52, TOP], [X1, TOP], [X1, .22], [.965, .235], [.455, .252]],
    ['cocina', [.965, .235], [X1, .22], [X1, .76], [.965, .775]], ['viento', [.58, .785], [.965, .775], [X1, .76], [X1, B], [.52, B]],
    ['orbita', [X0, .815], [.035, .8], [.58, .785], [.52, B], [X0, B]], ['jardin', [X0, .28], [.035, .265], [.035, .8], [X0, .815]]] },
};
// Filas de la página: cada línea va de borde a borde, con su inclinación.
const LINES = [[1.02, 1.07], [2.01, 1.95], [2.89, 2.95], [3.88, 3.88]], SPLIT = [[.525, .485], [.475, .525], [.53, .49]];
const lineY = (i, x) => mix(LINES[i][0], LINES[i][1], (x - X0) / (X1 - X0));
const PANELS = ['library', 'strip', 'pages', 'marks', 'night', 'accent'].map(id => $('#' + id));

// Corre cada lado hacia adentro: lo que queda entre viñetas es la calle.
function inset(p, d) {
  const n = p.length, L = p.map((a, i) => { const b = p[(i + 1) % n], dx = b[0] - a[0], dy = b[1] - a[1], l = Math.hypot(dx, dy); return [a[0] - dy / l * d, a[1] + dx / l * d, dx, dy] });
  return p.map((_, i) => { const a = L[(i + n - 1) % n], b = L[i], k = a[2] * b[3] - a[3] * b[2]; if (Math.abs(k) < 1e-6) return [b[0], b[1]]; const t = ((b[0] - a[0]) * b[3] - (b[1] - a[1]) * b[2]) / k; return [a[0] + a[2] * t, a[1] + a[3] * t] });
}
const bounds = p => { const x = p.map(q => q[0]), y = p.map(q => q[1]), l = Math.min(...x), t = Math.min(...y); return [l, t, Math.max(...x) - l, Math.max(...y) - t] };
function place(el, p) {
  const b = bounds(p);
  Object.assign(el.style, { left: b[0] + 'px', top: b[1] + 'px', width: b[2] + 'px', height: b[3] + 'px', clipPath: `polygon(${p.map(q => `${(q[0] - b[0]).toFixed(1)}px ${(q[1] - b[1]).toFixed(1)}px`).join(',')})` });
  return b;
}

/* ---------- Medidas y recorrido ---------- */
const stage = $('#stage'), plane = $('#plane'), track = $('#track'), hero = $('#hero'), map = $('#map'), wipe = $('#wipe'), order = $('#order'), note = $('#note'), BAR = 56;
let W, H, cam, wide, polys = [], keys = [], segs = [], total = 0, overview, mosaicKind;
const reduce = matchMedia('(prefers-reduced-motion:reduce)');
const HOLD = [1.5, 2.6, 1.9, 1.7, 1.9, 1.3];

function buildMosaic() {
  const M = MOSAIC[mosaicKind = wide ? 'land' : 'port'];
  $('#tiles').innerHTML = M.tiles.map(([k], i) => `<div class="tile" style="--i:${i}"><div class="scene" data-k="${k}">${SCENES[k][4]}</div></div>`).join('');
  setArt($('#tiles'));
}
function layout() {
  const probe = document.createElement('div'); probe.style.cssText = 'position:fixed;height:100svh'; document.body.append(probe);
  W = root.clientWidth; H = probe.offsetHeight - BAR; probe.remove();
  cam = !reduce.matches && H >= 440; wide = W > H * 1.02;
  root.classList.toggle('cam', cam);
  if (mosaicKind !== (wide ? 'land' : 'port')) buildMosaic();
  const M = MOSAIC[mosaicKind], g = Math.max(4, Math.min(W, H) * .0085), hH = cam ? H : hero.clientHeight;
  const px = p => p.map(([x, y]) => [x * W, (y === B ? lineY(0, x) : y) * hH]);
  if (cam) Object.assign(hero.style, { left: 0, top: 0, width: W + 'px', height: H + 'px' }); else hero.removeAttribute('style');
  place($('#title'), inset(px(M.title), g));
  const shapes = M.tiles.map(([k, ...p], i) => {
    const q = inset(px(p), g), tile = $('#tiles').children[i], b = place(tile, q), [w, h, fx, fy] = SCENES[k];
    // La escena cubre toda la viñeta y deja el foco en el medio de la parte que se ve.
    const vx = (Math.max(0, b[0]) + Math.min(W, b[0] + b[2])) / 2 - b[0], vy = (Math.max(0, b[1]) + Math.min(hH, b[1] + b[3])) / 2 - b[1], off = b[0] > W || b[0] + b[2] < 0, cover = Math.max(b[2] / w, b[3] / h) * 1.07, s = off ? cover : clamp(Math.max(vx / fx, (b[2] - vx) / (w - fx), vy / fy, (b[3] - vy) / (h - fy)) * 1.06, cover, cover * 1.4);
    const m = .025, x = clamp((off ? b[2] / 2 : vx) - fx * s, b[2] - w * s + w * s * m, -w * s * m), y = clamp(vy - fy * s, b[3] - h * s + h * s * m, -h * s * m);
    Object.assign(tile.firstChild.style, { left: x + 'px', top: y + 'px', width: w * s + 'px', height: h * s + 'px' });
    return q;
  });
  $('#lines').innerHTML = shapes.map((q, i) => `<path pathLength="1" style="--i:${i}" d="M${q.map(v => v.map(n => n.toFixed(1)).join(' ')).join('L')}Z"/>`).join('');

  if (!cam) { PANELS.forEach(p => p.removeAttribute('style')); track.style.height = ''; plane.style.transform = ''; wipe.style.display = ''; finish(); return }
  polys = PANELS.map((el, i) => {
    const r = i >> 1, right = i % 2 === 0, [a, b] = SPLIT[r], x = right ? [a, X1, X1, b] : [X0, a, b, X0];
    const q = inset([[x[0], lineY(r, x[0])], [x[1], lineY(r, x[1])], [x[2], lineY(r + 1, x[2])], [x[3], lineY(r + 1, x[3])]].map(([u, v]) => [u * W, v * H]), g);
    place(el, q); return q;
  });
  // Vista de la página entera
  const pw = (X1 - X0) * W, ph = (3.88 - TOP) * H, s = wide ? Math.min(.5 * W / pw, .93 * H / ph) : Math.min(.86 * W / pw, .66 * H / ph);
  const at = wide ? [.7 * W, .5 * H] : [.5 * W, .37 * H];
  overview = { x: .5 * W + (.5 * W - at[0]) / s, y: (TOP * H + ph / 2) + (.5 * H - at[1]) / s, s, r: 0 };
  const look = polys.map(q => { const b = bounds(q); return { x: b[0] + b[2] / 2, y: b[1] + b[3] / 2, s: 1, r: 0 } });
  keys = [{ x: W / 2, y: H / 2, s: 1, r: 0 }, ...look];
  segs = []; total = 0;
  const add = (o) => { o.at = total; total += o.len; segs.push(o) };
  add({ hold: 0, a: keys[0], len: .1 }); add({ a: keys[0], b: overview, len: 1, flat: 1 }); add({ hold: -1, a: overview, len: .5 }); add({ a: overview, b: keys[1], len: .9, flat: 1 });
  HOLD.forEach((len, i) => { add({ hold: i + 1, a: keys[i + 1], len }); if (i < 5) add({ a: keys[i + 1], b: keys[i + 2], len: .8, tilt: i % 2 ? 1 : -1 }) });
  add({ a: keys[6], wipe: 1, len: .7 });
  track.style.height = (total + 1) * H + 'px';
  // Recorrido de lectura
  const c = look.map(k => [k.x, k.y]), sw = 5 / s, tri = c.slice(1).map((p, i) => { const q = c[i], a = Math.atan2(p[1] - q[1], p[0] - q[0]) * 57.2958 + 180; return `<path class="tri" transform="translate(${mix(q[0], p[0], .5)} ${mix(q[1], p[1], .5)}) rotate(${a}) scale(${1.5 / s}) translate(-15 -12)" d="M9 12L22 3.15V20.85z"/>` });
  order.style.width = order.style.height = '1px';
  order.innerHTML = `<path id="way" pathLength="1" fill="none" stroke="var(--accent)" stroke-width="${sw}" stroke-linejoin="round" stroke-dasharray="1" d="M${c.map(p => p.join(' ')).join('L')}"/>${tri.join('')}`;
  // Mapa
  map.style.height = 84 * ph / pw + 'px';
  const ids = ['top', ...PANELS.map(p => p.id)], heroBox = [[X0, TOP], [X1, TOP], [X1, LINES[0][1]], [X0, LINES[0][0]]].map(([x, y]) => [x * W, y * H]);
  map.innerHTML = [heroBox, ...polys].map((q, i) => { const k = 84 / pw, b = bounds(q); return `<a href="#${ids[i]}" data-i="${i}" style="left:${(b[0] - X0 * W) * k + 1}px;top:${(b[1] - TOP * H) * k + 1}px;width:${b[2] * k - 2}px;height:${b[3] * k - 2}px;clip-path:polygon(${q.map(v => `${(v[0] - b[0]) / b[2] * 100}% ${(v[1] - b[1]) / b[3] * 100}%`)})"></a>` }).join('');
  labelMap(); now = -1; shown = -1; tick(0, true);
}

/* ---------- Qué pasa en cada viñeta según el avance (0 a 1) ---------- */
const flyers = [...$$('#keep img'), ...$$('#grid img')], veils = $$('.veil'), edges = $$('.edge'), cursor = $('.cursor'), segEls = $$('#segs i'), reel = $('#reel');
const SUM = RATIO.reduce((a, b) => a + b), CUM = RATIO.map((_, i) => RATIO.slice(0, i).reduce((a, b) => a + b, 0));
let pen = 0, touchedMarks = false, touchedNight = false, filter = 0;
const play = {
  library(t) { const el = PANELS[0], pw = el.clientWidth, ph = el.clientHeight; flyers.forEach((im, i) => { const k = 1 - ease(span(t, .1 + i * .035, .52 + i * .035)), f = FLY[i]; im.style.transform = k ? `translate(${f[0] * .8 * k * pw / 100}px,${f[1] * k * ph / 100}px) rotate(${f[2] * k}deg) scale(${1 + (f[3] - 1) * k})` : '' }) },
  strip(t) {
    const box = reel.parentNode, full = reel.offsetHeight - box.clientHeight, y = t * full;
    if (cam) reel.style.transform = `translateY(${-y}px)`;
    const c = (y + box.clientHeight * .5) / reel.offsetHeight * SUM; let i = CUM.findLastIndex(v => v <= c); i = Math.max(0, i);
    const f = (c - CUM[i]) / RATIO[i], A = FLOOR[i], B2 = FLOOR[Math.min(7, i + 1)], k = span(f, .6, 1);
    PANELS[1].style.backgroundColor = `rgb(${A.map((v, j) => Math.round(mix(v, B2[j], k)))})`;
    segEls.forEach((s, j) => s.style.setProperty('--v', clamp((c - CUM[j]) / RATIO[j]).toFixed(3)));
    const n = i >= 5 ? 2 : 1; if ($('#chap').dataset.n != n) { $('#chap').dataset.n = n; $('#chap').textContent = `${ui.chapter} ${n}` }
  },
  pages(t) {
    const u = span(t, .12, .92) * 9 - .5;
    veils.forEach((v, i) => v.style.opacity = (.86 * (1 - span(u, i - .55, i - .1))).toFixed(3));
    edges.forEach((v, i) => v.style.opacity = t >= .985 ? 0 : (span(u, i - .5, i - .2) * (1 - span(u, i + .4, i + .7))).toFixed(3));
    const q = clamp(u, 0, 8), i = Math.min(7, Math.floor(q)), k = ease(span(q - i, .35, .95)), s = cursor.parentNode, a = STOPS[i], b = STOPS[i + 1];
    cursor.style.transform = `translate(${mix(a[0], b[0], k) * s.clientWidth}px,${mix(a[1], b[1], k) * s.clientHeight}px)`; cursor.style.opacity = t >= .985 ? 0 : 1;
  },
  marks(t) { if (touchedMarks) return; auto.forEach((g, i) => { const n = Math.round(span(t, .2 + i * .22, .38 + i * .22) * g.length); g.forEach((w, j) => j < n ? w.dataset.m = i : delete w.dataset.m) }) },
  night(t) { PANELS[4].style.setProperty('--dark', (.9 * span(t, .1, .6)).toFixed(3)); PANELS[4].style.setProperty('--rise', ease(span(t, 0, .35)).toFixed(3)); if (!touchedNight) setFilter(Math.min(3, Math.floor(span(t, .14, .98) * 4))) },
  accent() { },
};
function finish() { play.library(1); play.strip(0); play.pages(1); play.marks(1); play.night(1); root.classList.remove('away') }

/* ---------- Cámara ---------- */
let now = -1, shown = -1, last = 0, mx = 0, my = 0, px = 0, py = 0, mouse = false;
const where = () => clamp((scrollY - track.offsetTop) / H, 0, total + 1);
function tick(time, force) {
  const dt = Math.min(.05, (time - last) / 1000 || .016); last = time;
  if (!cam) return;
  const goal = where(); now = now < 0 || force || Math.abs(goal - now) > 3 ? goal : now + (goal - now) * (1 - Math.exp(-dt * 11)); if (Math.abs(goal - now) < .0004) now = goal;
  const live = now < 1.3; px += (mx - px) * (1 - Math.exp(-dt * 5)); py += (my - py) * (1 - Math.exp(-dt * 5));
  if (live) heroMove(time);
  if (now === shown && !force) return; shown = now;
  root.classList.toggle('away', !live);
  const u = Math.min(now, total - 1e-6), i = segs.findLastIndex(s => s.at <= u), g = segs[i], t = clamp((u - g.at) / g.len); let c = g.a;
  if (g.b) {
    const e = ease(t), dip = g.flat ? 1 : 1 - .2 * Math.sin(Math.PI * t), s = Math.exp(mix(Math.log(g.a.s), Math.log(g.b.s), e)) * dip;
    // Al alejarse o acercarse, el centro sigue a la escala para que el zoom no se desvíe.
    const k = Math.abs(g.a.s - g.b.s) > .01 ? (1 / g.a.s - 1 / (s / dip)) / (1 / g.a.s - 1 / g.b.s) : e;
    c = { x: mix(g.a.x, g.b.x, k), y: mix(g.a.y, g.b.y, k), s, r: g.tilt ? g.tilt * 1.6 * Math.sin(Math.PI * t) : 0 };
  }
  plane.style.transform = `translate(${W / 2}px,${H / 2}px) rotate(${c.r.toFixed(3)}deg) scale(${c.s.toFixed(5)}) translate(${(-c.x).toFixed(2)}px,${(-c.y).toFixed(2)}px)`;
  // Cada viñeta arranca un poco antes de que llegue la cámara.
  segs.forEach(s => { if (s.hold > 0) { const a = s.at - .4, p = clamp((u - a) / (s.len + .3)); if (s.p !== p) { s.p = p; play[PANELS[s.hold - 1].id](p) } } });
  const o = span(u, .75, 1.1) * (1 - span(u, 1.62, 2)); note.style.opacity = o; order.style.opacity = span(u, .9, 1.05) * (1 - span(u, 1.9, 2.25));
  const way = $('#way'); if (way) way.style.strokeDashoffset = 1 - span(u, .95, 1.6);
  const act = g.hold > 0 ? g.hold : g.hold === 0 ? 0 : g.b && t > .5 ? keys.indexOf(g.b) : keys.indexOf(g.a);
  map.classList.toggle('show', u > 2.1 && u < total - .6); $$('a', map).forEach((a, j) => j === act ? a.setAttribute('aria-current', 'true') : a.removeAttribute('aria-current'));
  // El triángulo del logo crece hasta ser el fondo de la instalación.
  if (g.wipe && t > 0) {
    const r = $('#bigtri').getBoundingClientRect(), b = stage.getBoundingClientRect(), x = r.left - b.left, y = r.top - b.top, cx = x + r.width * .64, cy = y + r.height / 2, k = Math.exp(ease(span(t, 0, .48)) * Math.log(Math.max(W, H) * 5 / r.width));
    wipe.style.display = 'block'; wipe.style.clipPath = `polygon(${[[x, cy], [x + r.width, y], [x + r.width, y + r.height]].map(([a, d]) => `${(cx + (a - cx) * k).toFixed(1)}px ${(cy + (d - cy) * k).toFixed(1)}px`)})`;
  } else wipe.style.display = 'none';
}
function heroMove(time) {
  if (!mouse) { const s = time / 1000; mx = Math.sin(s * .5) * .5; my = Math.cos(s * .37) * .4 }
  const d = Math.min(W, 1400) * .011;
  $$('[data-d]', $('#tiles')).forEach(e => e.style.translate = `${(-px * d * e.dataset.d).toFixed(2)}px ${(-py * d * e.dataset.d).toFixed(2)}px`);
  const ir = $('#iris'); if (ir) ir.setAttribute('transform', `translate(${(px * 46).toFixed(1)} ${(py * 24).toFixed(1)})`);
}
addEventListener('pointermove', e => { if (e.pointerType !== 'mouse') return; mouse = true; mx = e.clientX / innerWidth * 2 - 1; my = e.clientY / innerHeight * 2 - 1 }, { passive: true });
(function loop(t) { tick(t); requestAnimationFrame(loop) })(0);

const goTo = i => { const s = segs.find(s => s.hold === i); if (s) scrollTo({ top: track.offsetTop + (i ? s.at + .45 : 0) * H }) };
addEventListener('click', e => { const a = e.target.closest('a[href^="#"]'); if (!a || !cam) return; const id = a.hash.slice(1), i = id === 'top' ? 0 : PANELS.findIndex(p => p.id === id) + 1; if (id === 'top' || i) { e.preventDefault(); goTo(i) } });
// Con Tab, la cámara va a la viñeta del control enfocado.
plane.addEventListener('focusin', e => { if (!cam || !e.target.matches(':focus-visible')) return; const i = PANELS.findIndex(p => p.contains(e.target)) + 1, s = segs.find(s => s.hold === i), u = where(); if (s && (u < s.at - .2 || u > s.at + s.len)) goTo(i) });

/* ---------- Resaltador ---------- */
let words = [], auto = [], from = -1;
const epub = $('#epub');
function book() {
  const [title, ps] = ui.book; auto = [[], [], []]; words = [];
  epub.innerHTML = `<h3></h3>`; epub.firstChild.textContent = title;
  ps.forEach(t => { const p = document.createElement('p'); let g = -1; t.split(/(\*\d?)/).forEach(part => { const m = part.match(/^\*(\d?)$/); if (m) { g = m[1] ? m[1] - 1 : -1; return } (part.match(/\s*\S+\s*|\s+/g) || []).forEach(w => { const s = document.createElement('span'); s.textContent = w; s.dataset.w = words.length; words.push(s); if (g >= 0) auto[g].push(s); p.append(s) }) }); epub.append(p) });
}
const wordAt = e => { const s = document.elementFromPoint(e.clientX, e.clientY)?.closest?.('[data-w]'); return s ? +s.dataset.w : -1 };
let before = [];
const paint = to => { if (to < 0) return; const [a, b] = from < to ? [from, to] : [to, from]; words.forEach((w, i) => { const m = i >= a && i <= b ? pen : before[i]; m == null ? delete w.dataset.m : w.dataset.m = m }) };
epub.addEventListener('pointerdown', e => { from = wordAt(e); if (from < 0) return; touchedMarks = true; before = words.map(w => w.dataset.m); if (e.pointerType === 'mouse') paint(from) });
addEventListener('pointermove', e => { if (from >= 0 && e.buttons) { const w = wordAt(e); if (w !== from || e.pointerType === 'mouse') paint(w) } });
addEventListener('pointerup', e => { if (from >= 0 && e.pointerType !== 'mouse' && wordAt(e) === from) paint(from); from = -1 });
addEventListener('pointercancel', () => { from = -1 });
function pens() {
  const el = $('#pens'); el.setAttribute('aria-label', ui.pen);
  el.innerHTML = ui.penNames.map((n, i) => `<button type="button" class="c${i}" aria-label="${ui.pen} ${n}" aria-pressed="${i === pen}"></button>`).join('') + `<button type="button" class="er">${ui.erase}</button>`;
  [...el.children].forEach((b, i) => b.onclick = () => { if (i < 4) { pen = i; [...el.children].slice(0, 4).forEach((x, j) => x.setAttribute('aria-pressed', j === i)) } else { touchedMarks = true; words.forEach(w => delete w.dataset.m) } });
}

/* ---------- Filtros: las mismas cuentas que filter_tint() e invert_lightness() de la app ---------- */
const TINT = [[255, 255, 255], [150, 150, 150], [235, 200, 150], [220, 220, 220]];
function setFilter(i) { filter = i; paintFilter(); $$('#filters button').forEach((b, j) => b.setAttribute('aria-pressed', j === i)) }
function paintFilter() {
  const k = $('#strength').value / 100, c = TINT[filter].map(v => Math.round(mix(255, v, k))), lit = $('#lit').style, inv = filter === 3;
  lit.setProperty('--tint', `rgb(${c})`); lit.setProperty('--inv', +inv); lit.setProperty('--halo', `rgba(${inv ? [90, 96, 200] : c},${inv ? .22 : filter ? .2 : .45})`); $('#strengthOut').textContent = $('#strength').value + ' %';
}
$('#strength').oninput = () => { touchedNight = true; paintFilter() };
const filters = () => { const el = $('#filters'); el.innerHTML = ui.filters.map(n => `<button type="button">${n}</button>`).join(''); [...el.children].forEach((b, i) => b.onclick = () => { touchedNight = true; setFilter(i) }); setFilter(filter) };

/* ---------- Acentos ---------- */
const ACC = ['#E8A33D', '#F28C4B', '#D8BA73', '#8C9EFF', '#68B2FF', '#54CECE', '#78D490', '#FF96BC'];
let accent = 0;
const setAccent = i => { accent = i; root.style.setProperty('--accent', ACC[i]); $$('#swatches button').forEach((b, j) => b.setAttribute('aria-pressed', j === i)) };
const swatches = () => { const el = $('#swatches'); el.innerHTML = ui.accents.map((n, i) => `<button type="button" style="--c:${ACC[i]}">${n}</button>`).join(''); [...el.children].forEach((b, i) => b.onclick = () => setAccent(i)); setAccent(accent) };

/* ---------- Instalación ---------- */
const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;'), cmd = c => `<div class="cmd"><code>${esc(c)}</code><button type="button">${ui.copy}</button><p class="aviso" role="status"></p></div>`;
let sys = /Linux|X11/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent) ? 1 : 0;
function steps() {
  const s = ui.steps, li = (h, b) => `<li><h3>${h}</h3>${b}</li>`, file = name => `<a class="btn" href="${RELEASE}${name}">${name}</a>`;
  $('#steps').innerHTML = sys
    ? `<div class="way"><h3>${s.line}</h3><small>${s.lineNote}</small>${cmd(LINUX)}</div><div class="way"><h3>${s.hand}</h3><small>${s.handNote}</small>${file(s.linux)}</div><p class="aside">${s.java}</p>`
    : `<ol>${li(s.winGet, `<small>${s.winNote}</small>${file(s.win)}`)}${li(s.warn, `<small>${s.warnNote}</small>`)}</ol><div class="way"><h3>${s.shell}</h3><small>${s.shellNote}</small>${cmd(WINDOWS)}</div><p class="aside">${s.winWarn}</p><p class="aside">${s.java}</p>`;
}
function tabs() {
  const el = $('#tabs'); el.innerHTML = SYSTEMS.map((n, i) => `<button type="button" role="tab" aria-controls="steps" aria-selected="${i === sys}" tabindex="${i === sys ? 0 : -1}">${n}</button>`).join('');
  const pick = (i, f) => { sys = i; [...el.children].forEach((b, j) => { b.setAttribute('aria-selected', j === i); b.tabIndex = j === i ? 0 : -1 }); if (f) el.children[i].focus(); steps() };
  [...el.children].forEach((b, i) => { b.onclick = () => pick(i); b.onkeydown = e => { const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key]; if (d) { e.preventDefault(); pick((i + d + SYSTEMS.length) % SYSTEMS.length, true) } } });
}
// Copia desde un campo oculto, que anda sin permiso; si no puede, prueba con el portapapeles del navegador.
function copyText(text, back) {
  const t = document.createElement('textarea'); t.value = text; t.readOnly = true; t.setAttribute('aria-hidden', 'true'); t.style.cssText = 'position:fixed;top:0;left:0;opacity:0;font-size:16px';
  document.body.append(t); t.focus({ preventScroll: true }); t.setSelectionRange(0, text.length);
  let ok = false; try { ok = document.execCommand('copy') } catch { }
  t.remove(); back.focus({ preventScroll: true });
  return ok ? Promise.resolve() : navigator.clipboard ? navigator.clipboard.writeText(text) : Promise.reject();
}
$('#steps').addEventListener('click', e => {
  const b = e.target.closest('.cmd button'); if (!b) return;
  const code = b.previousElementSibling, note = b.nextElementSibling; note.textContent = '';
  copyText(code.textContent, b).then(() => {
    b.textContent = ui.copied; b.classList.add('copied'); clearTimeout(b.wait);
    b.wait = setTimeout(() => { b.textContent = ui.copy; b.classList.remove('copied') }, 1800);
  }, () => { getSelection().selectAllChildren(code); note.textContent = ui.copyFail });
});

/* ---------- Idioma ---------- */
function setArt(r = document) { $$('[data-art]', r).forEach(i => { const s = art(i.dataset.art); if (!i.closest('.hero')) i.fetchPriority = 'low'; if (i.getAttribute('src') !== s) i.src = s }) }
const labelMap = () => { map.setAttribute('aria-label', ui.mapLabel); $$('a', map).forEach((a, i) => { a.setAttribute('aria-label', ui.scenes[i]); a.title = ui.scenes[i] }) };
function setLang(l) {
  lang = l; ui = UI[l]; root.lang = l; document.title = ui.title;
  const T = l === 'es' ? { ...EN, ...ES } : EN; $$('[data-t]').forEach(e => e.innerHTML = T[e.dataset.t]);
  const b = $('#lang'); b.textContent = l === 'es' ? 'English' : 'Español'; b.lang = l === 'es' ? 'en' : 'es'; b.setAttribute('aria-label', l === 'es' ? 'See this page in English' : 'Ver esta página en español');
  $$('.go').forEach(e => e.textContent = ui.go); delete $('#chap').dataset.n;
  $('#has').innerHTML = ui.has.map(t => `<li>${t}</li>`).join(''); $('#not').innerHTML = ui.not.map(t => `<li>${t}</li>`).join('');
  touchedMarks = false; book(); pens(); filters(); swatches(); tabs(); steps(); setArt(); labelMap(); segs.forEach(s => delete s.p); shown = -1; if (cam === false) finish();
}
$('#lang').onclick = () => { setLang(lang === 'es' ? 'en' : 'es'); store.set('koma-lang', lang) };

setLang(lang); layout();
let rs; addEventListener('resize', () => { clearTimeout(rs); rs = setTimeout(() => { if (root.clientWidth === W && Math.abs(innerHeight - BAR - H) < 130 && matchMedia('(pointer:coarse)').matches) return; const u = now; layout(); if (cam && u > 0 && u < total) scrollTo({ top: track.offsetTop + u * H, behavior: 'instant' }) }, 120) });
reduce.addEventListener('change', layout);
}
