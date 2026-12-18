const rnd = (a, b) => a + Math.random() * (b - a);
const pick = (a) => a[Math.floor(Math.random() * a.length)];
const TAU = 6.2832;
const SNOW = { w: 1, shape: 'dot', dir: 1, size: [0.8, 2.5], cols: [['#FFFFFF', '#FFFFFF']], alpha: [0.45, 0.95], settle: true, motion: 'drift' };
const CONF = (cols) => ({ w: 8, shape: 'confetti', dir: 1, size: [2.6, 4.2], cols, alpha: [0.9, 1], settle: true, motion: 'tumble', slow: 0.75 });
const THEMES = {
  winter: { name: 'Winter', toast: 'It snows in Dilla until 6 January.', n: 130, types: [SNOW], pile: true },
  lucia: { name: 'Lucia', toast: 'Lucia candles are lit today.', n: 80, types: [SNOW], pile: true, crowns: 'lucia', arch: true },
  christmas: { name: 'Christmas', toast: 'Christmas lights and hats are out until 26 Dec.', n: 140, types: [SNOW], pile: true, lights: true, sit: 'santa' },
  newyear: { name: 'New Year', toast: 'New Year’s fireworks are on until 1 Jan.', n: 54, fireworks: true,
    types: [CONF([['#F2C14E', '#FFE9A8'], ['#C9CED6', '#FFFFFF'], ['#5AA8E6', '#B8DCF7'], ['#E8B93A', '#FFF1C2']]),
            { w: 1, shape: 'streamer', dir: 1, size: [3.2, 4.4], cols: [['#F2C14E', '#FFE9A8'], ['#8CC4F0', '#D6ECFB'], ['#E4E8EE', '#FFFFFF']], alpha: [0.9, 1], settle: false, motion: 'tumble', slow: 0.6 }] },
  valentines: { name: 'Valentine’s', toast: 'Valentine’s petals are falling today.', n: 34,
    types: [{ w: 5, shape: 'rose', dir: 1, size: [4.6, 6.8], cols: [['#C2304F', '#E8607C'], ['#D94A6A', '#F28CA3'], ['#A32043', '#D4486A'], ['#F08AA2', '#FBC4D0']], alpha: [0.9, 1], settle: true, motion: 'flutter', slow: 0.55, sway: 1 },
            { w: 1, shape: 'heart', dir: -1, size: [4.2, 6.4], cols: [['#FF6E8E', '#FFC2D0'], ['#FF8FA8', '#FFD9E1']], alpha: [0.85, 0.95], settle: false, motion: 'rise', slow: 0.5 }] },
  aprilfools: { name: 'April Fools’', toast: 'It snows upwards today. April Fools’.', n: 130, types: [{ ...SNOW, dir: -1 }], pile: true },
  easter: { name: 'Easter', toast: 'Easter eggs are out until 29 Mar.', n: 16, sit: 'egg',
    types: [{ w: 1, shape: 'feather', dir: 1, size: [5.5, 8], cols: [['#FFE27A', '#FFF6C9'], ['#FFF1B0', '#FFFFFF'], ['#F7F3E6', '#FFFFFF'], ['#FFD16A', '#FFEDB5']], alpha: [0.9, 1], settle: true, motion: 'flutter', slow: 0.34, sway: 1.7 }] },
  valborg: { name: 'Valborg', toast: 'The Valborg bonfire is lit today.', n: 46, fire: true,
    types: [{ w: 1, shape: 'ember', dir: -1, size: [0.9, 2], cols: [['#FFB35A', '#FFE2A8'], ['#FF8A3D', '#FFD16A'], ['#FFD16A', '#FFF3C4'], ['#FF6E4A', '#FFB35A']], alpha: [0.8, 1], settle: false, motion: 'rise', slow: 1.5 }] },
  midsommar: { name: 'Midsommar', toast: 'Midsommar flowers are out until 26 Jun.', n: 30, crowns: 'flowers', bloom: true,
    types: [{ w: 3, shape: 'petal', dir: 1, size: [2.6, 3.8], cols: [['#FFFFFF', '#FFFFFF'], ['#FFE27A', '#FFF6C9'], ['#7FB6F2', '#C4DEFA'], ['#F5A3BE', '#FCD3E0'], ['#C9A8FF', '#E6D8FF']], alpha: [0.9, 1], settle: true, motion: 'flutter', slow: 0.5, sway: 0.9 },
            { w: 2, shape: 'birch', dir: 1, size: [3.8, 5.2], cols: [['#6FBF6A', '#A6DE9C'], ['#58A85C', '#8FD08A'], ['#8ED07F', '#C2EDB5']], alpha: [0.9, 1], settle: true, motion: 'flutter', slow: 0.6, sway: 1.2 }] },
  halloween: { name: 'Halloween', toast: 'Halloween pumpkins are out today.', n: 26, webs: true, sit: 'pumpkin',
    types: [{ w: 1, shape: 'maple', dir: 1, size: [5, 7.5], cols: [['#E8842C', '#8A3D10'], ['#C75B1E', '#6E2B0C'], ['#F2A541', '#9A5A12'], ['#9A4A1C', '#4F230B'], ['#B13A1E', '#5E170A']], alpha: [0.95, 1], settle: true, motion: 'flutter', slow: 0.62, sway: 1.5 }] },
  birthday: { name: 'Birthday', toast: 'It is Dilla’s birthday today.', n: 44, balloons: true, sit: 'party',
    types: [CONF([['#5AA8E6', '#B8DCF7'], ['#58D06E', '#B5F0BF'], ['#F2C14E', '#FFE9A8'], ['#FF6E8E', '#FFC2D0'], ['#B58CFF', '#E0D0FF']])] },
};
const ORDER = ['winter', 'lucia', 'christmas', 'newyear', 'valentines', 'aprilfools', 'easter', 'valborg', 'midsommar', 'halloween', 'birthday'];
const BULBS = ['#FF5A5A', '#FFC94D', '#58D06E', '#5AA8E6', '#FF8FB0'];
const BALLOONS = [['#5AA8E6', '#A9D4F5'], ['#FF6E8E', '#FFB9C8'], ['#F2C14E', '#FFE7A6'], ['#58D06E', '#ABEBB6'], ['#B58CFF', '#DCCBFF']];
const EGGS = [['#F7C6D9', '#E86A9A'], ['#BFE3F7', '#3F8FD0'], ['#FDE9A9', '#E8A23A'], ['#CDEFC5', '#3FA35A'], ['#E0D0FF', '#8A63D2']];

// ---------- drawing: every shape is drawn around 0,0 and r is its half size ----------
const SHAPES = {
  dot(c, r) { c.beginPath(); c.arc(0, 0, r, 0, TAU); c.fill(); },
  confetti(c, r, f) { const k = Math.cos(f.spin || 0); c.scale(1, Math.abs(k) * 0.9 + 0.1); c.fillStyle = k > 0 ? f.col[0] : f.col[1]; c.fillRect(-r, -r * 0.55, r * 2, r * 1.1); },
  streamer(c, r, f, t) {
    c.strokeStyle = f.col[0]; c.lineWidth = 1.7; c.lineCap = 'round'; c.beginPath();
    for (let j = 0; j <= 16; j++) { const x = Math.sin(j * 0.75 + t * 0.004 + f.ph) * r, y = (j - 8) * 2.6; j ? c.lineTo(x, y) : c.moveTo(x, y); }
    c.stroke();
    c.strokeStyle = f.col[1]; c.lineWidth = 0.7; c.beginPath();
    for (let j = 0; j <= 16; j++) { const x = Math.sin(j * 0.75 + t * 0.004 + f.ph) * r - 0.4, y = (j - 8) * 2.6; j ? c.lineTo(x, y) : c.moveTo(x, y); }
    c.stroke();
  },
  heart(c, r, f) {
    const p = () => { c.beginPath(); c.moveTo(0, r * 0.95); c.bezierCurveTo(-r * 1.7, -r * 0.15, -r * 0.85, -r * 1.35, 0, -r * 0.45); c.bezierCurveTo(r * 0.85, -r * 1.35, r * 1.7, -r * 0.15, 0, r * 0.95); };
    c.shadowColor = f.col[0]; c.shadowBlur = 8; p(); c.fill(); c.shadowBlur = 0;
    c.fillStyle = f.col[1]; c.globalAlpha *= 0.7; c.beginPath(); c.ellipse(-r * 0.42, -r * 0.42, r * 0.22, r * 0.34, -0.6, 0, TAU); c.fill();
  },
  rose(c, r, f) {
    c.beginPath(); c.moveTo(0, r); c.bezierCurveTo(r * 1.25, r * 0.5, r * 1.05, -r * 0.95, r * 0.18, -r * 0.8); c.lineTo(0, -r * 0.58); c.lineTo(-r * 0.18, -r * 0.8); c.bezierCurveTo(-r * 1.05, -r * 0.95, -r * 1.25, r * 0.5, 0, r); c.fill();
    c.fillStyle = f.col[1]; c.globalAlpha *= 0.55; c.beginPath(); c.ellipse(-r * 0.22, -r * 0.05, r * 0.3, r * 0.55, 0.25, 0, TAU); c.fill();
  },
  petal(c, r, f) { c.beginPath(); c.ellipse(0, 0, r, r * 0.52, 0, 0, TAU); c.fill(); c.fillStyle = 'rgba(0,0,0,.12)'; c.beginPath(); c.ellipse(r * 0.45, 0, r * 0.4, r * 0.2, 0, 0, TAU); c.fill(); },
  birch(c, r, f) {
    c.beginPath(); c.moveTo(0, -r * 1.25); c.bezierCurveTo(r * 0.95, -r * 0.5, r * 0.8, r * 0.65, 0, r); c.bezierCurveTo(-r * 0.8, r * 0.65, -r * 0.95, -r * 0.5, 0, -r * 1.25); c.fill();
    c.strokeStyle = f.col[1]; c.lineWidth = 0.6; c.beginPath(); c.moveTo(0, -r * 1.1); c.lineTo(0, r * 1.35);
    for (const y of [-0.5, 0, 0.45]) { c.moveTo(0, r * y + r * 0.15); c.lineTo(r * 0.5, r * y - r * 0.15); c.moveTo(0, r * y + r * 0.15); c.lineTo(-r * 0.5, r * y - r * 0.15); }
    c.stroke();
  },
  maple(c, r, f) {
    const P = [[0, -1.05], [0.2, -0.5], [0.72, -0.72], [0.52, -0.2], [1.02, 0.02], [0.5, 0.22], [0.42, 0.7], [0.08, 0.45]];
    c.beginPath(); c.moveTo(0, r * 0.5);
    for (let i = P.length - 1; i >= 0; i--) c.lineTo(-P[i][0] * r, P[i][1] * r);
    for (let i = 1; i < P.length; i++) c.lineTo(P[i][0] * r, P[i][1] * r);
    c.closePath(); c.lineJoin = 'round'; c.fill();
    c.strokeStyle = f.col[1]; c.lineWidth = 0.7; c.lineCap = 'round'; c.beginPath(); c.moveTo(0, -r * 0.9); c.lineTo(0, r * 1.25);
    c.moveTo(0, r * 0.3); c.lineTo(r * 0.62, -r * 0.6); c.moveTo(0, r * 0.3); c.lineTo(-r * 0.62, -r * 0.6); c.moveTo(0, r * 0.35); c.lineTo(r * 0.85, r * 0.02); c.moveTo(0, r * 0.35); c.lineTo(-r * 0.85, r * 0.02); c.stroke();
  },
  feather(c, r, f) {
    const L = r * 1.9;
    c.beginPath(); c.moveTo(-L * 0.72, r * 0.08); c.quadraticCurveTo(-L * 0.1, -r * 0.95, L * 0.95, -r * 0.18); c.quadraticCurveTo(-L * 0.02, r * 0.78, -L * 0.72, r * 0.08); c.fill();
    c.fillStyle = f.col[1]; c.globalAlpha *= 0.6; c.beginPath(); c.moveTo(-L * 0.6, 0); c.quadraticCurveTo(-L * 0.05, -r * 0.6, L * 0.8, -r * 0.16); c.quadraticCurveTo(0, -r * 0.05, -L * 0.6, 0); c.fill(); c.globalAlpha /= 0.6;
    c.strokeStyle = 'rgba(120,90,20,.35)'; c.lineWidth = 0.5; c.beginPath();
    for (const u of [-0.35, -0.05, 0.25, 0.52]) { c.moveTo(L * u, -r * 0.08); c.lineTo(L * u + r * 0.3, -r * 0.55); c.moveTo(L * u, 0); c.lineTo(L * u + r * 0.25, r * 0.42); }
    c.stroke();
    c.strokeStyle = 'rgba(255,255,255,.85)'; c.lineWidth = 0.8; c.lineCap = 'round'; c.beginPath(); c.moveTo(-L * 1.05, r * 0.2); c.quadraticCurveTo(-L * 0.1, -r * 0.2, L * 0.9, -r * 0.16); c.stroke();
  },
  ember(c, r, f) {
    c.strokeStyle = f.col[0]; c.lineWidth = r; c.lineCap = 'round'; c.globalAlpha *= 0.5; c.beginPath(); c.moveTo(0, 0); c.lineTo(-(f.dx || 0) * 2.5, -f.vy * 2.5); c.stroke(); c.globalAlpha /= 0.5;
    c.shadowColor = f.col[0]; c.shadowBlur = 7; c.fillStyle = f.col[1]; c.beginPath(); c.arc(0, 0, r, 0, TAU); c.fill(); c.shadowBlur = 0;
  },
};
const SIT = {
  egg(c, s, v, t) {
    const [base, ink] = EGGS[v % 5], pat = Math.floor(v / 5) % 3, rx = 5.2 * s, ry = 6.8 * s;
    c.fillStyle = 'rgba(0,0,0,.35)'; c.beginPath(); c.ellipse(0, 0.6, rx * 0.9, 1.4, 0, 0, TAU); c.fill();
    c.save(); c.beginPath(); c.moveTo(0, -ry * 2); c.bezierCurveTo(rx * 1.25, -ry * 1.75, rx * 1.3, 0, 0, 0); c.bezierCurveTo(-rx * 1.3, 0, -rx * 1.25, -ry * 1.75, 0, -ry * 2); c.closePath(); c.fillStyle = base; c.fill(); c.clip();
    c.strokeStyle = ink; c.fillStyle = ink; c.lineWidth = 1.2 * s; c.lineJoin = 'round';
    if (pat === 0) { for (const y of [-ry * 1.25, -ry * 0.65]) { c.beginPath(); for (let i = -4; i <= 4; i++) { const x = i * rx * 0.3; i === -4 ? c.moveTo(x, y) : c.lineTo(x, y + (i % 2 ? -1.6 : 1.6) * s); } c.stroke(); } }
    else if (pat === 1) { for (const [x, y] of [[-2.4, -3.2], [2, -4.6], [-0.6, -8], [2.8, -9], [-3, -6.6], [0.4, -11]]) { c.beginPath(); c.arc(x * s, y * s, 0.95 * s, 0, TAU); c.fill(); } }
    else { c.lineWidth = 1.6 * s; for (const y of [-ry * 1.45, -ry * 0.95, -ry * 0.45]) { c.beginPath(); c.moveTo(-rx * 1.3, y); c.quadraticCurveTo(0, y + 1.8 * s, rx * 1.3, y); c.stroke(); } }
    c.fillStyle = 'rgba(0,0,0,.14)'; c.beginPath(); c.ellipse(rx * 0.55, -ry * 0.75, rx * 0.7, ry * 0.95, 0, 0, TAU); c.fill();
    c.restore();
    c.fillStyle = 'rgba(255,255,255,.75)'; c.beginPath(); c.ellipse(-rx * 0.38, -ry * 1.45, rx * 0.17, ry * 0.3, 0.5, 0, TAU); c.fill();
  },
  pumpkin(c, s, v, t) {
    const w = 9 * s, h = 7.2 * s, fl = 0.72 + 0.28 * Math.sin(t * 0.011 + v * 2) * Math.sin(t * 0.023 + v);
    const g = c.createRadialGradient(0, -h, 1, 0, -h, 26 * s); g.addColorStop(0, 'rgba(255,170,60,' + (0.3 * fl).toFixed(3) + ')'); g.addColorStop(1, 'rgba(255,170,60,0)'); c.fillStyle = g; c.fillRect(-28 * s, -h - 28 * s, 56 * s, 56 * s);
    c.fillStyle = 'rgba(0,0,0,.4)'; c.beginPath(); c.ellipse(0, 0.4, w * 0.9, 1.6, 0, 0, TAU); c.fill();
    c.strokeStyle = '#5E7A32'; c.lineWidth = 2 * s; c.lineCap = 'round'; c.beginPath(); c.moveTo(0, -h * 1.85); c.quadraticCurveTo(1 * s, -h * 2.3, 3.4 * s, -h * 2.3); c.stroke();
    for (const [dx, rw, col] of [[-0.56, 0.52, '#C9601A'], [0.56, 0.52, '#C9601A'], [-0.28, 0.5, '#E07A22'], [0.28, 0.5, '#E07A22'], [0, 0.42, '#F28F2E']]) { c.fillStyle = col; c.beginPath(); c.ellipse(dx * w, -h, rw * w, h, 0, 0, TAU); c.fill(); }
    c.fillStyle = 'rgba(255,214,110,' + (0.75 + 0.25 * fl).toFixed(3) + ')'; c.shadowColor = '#FFB03A'; c.shadowBlur = 5 * fl;
    const face = Math.floor(v / 5) % 3;
    for (const sx of [-1, 1]) { c.beginPath(); if (face === 0) { c.moveTo(sx * 2 * s, -h * 1.02); c.lineTo(sx * 5.4 * s, -h * 1.1); c.lineTo(sx * 3.6 * s, -h * 1.5); } else if (face === 1) c.arc(sx * 3.6 * s, -h * 1.24, 1.7 * s, 0, TAU); else { c.moveTo(sx * 1.6 * s, -h * 1.02); c.lineTo(sx * 5.8 * s, -h * 1.42); c.lineTo(sx * 5.2 * s, -h * 1.0); } c.closePath(); c.fill(); }
    c.beginPath(); c.moveTo(-5.6 * s, -h * 0.72); c.lineTo(-3.4 * s, -h * 0.52); c.lineTo(-1.6 * s, -h * 0.74); c.lineTo(0, -h * 0.5); c.lineTo(1.6 * s, -h * 0.74); c.lineTo(3.4 * s, -h * 0.52); c.lineTo(5.6 * s, -h * 0.72); c.lineTo(4 * s, -h * 0.2); c.quadraticCurveTo(0, -h * 0.02, -4 * s, -h * 0.2); c.closePath(); c.fill(); c.shadowBlur = 0;
  },
  santa(c, s) {
    c.rotate(-0.3);
    c.fillStyle = '#D8283A'; c.beginPath(); c.moveTo(-9 * s, 0); c.quadraticCurveTo(-5 * s, -15 * s, 6 * s, -15.5 * s); c.quadraticCurveTo(13 * s, -14 * s, 13.5 * s, -5 * s); c.quadraticCurveTo(10 * s, -9 * s, 8 * s, -8 * s); c.quadraticCurveTo(9 * s, -3 * s, 9 * s, 0); c.closePath(); c.fill();
    c.fillStyle = '#A81B2B'; c.beginPath(); c.moveTo(1 * s, -14.6 * s); c.quadraticCurveTo(8 * s, -12 * s, 8 * s, -8 * s); c.quadraticCurveTo(9 * s, -3 * s, 9 * s, 0); c.lineTo(4 * s, 0); c.quadraticCurveTo(5 * s, -8 * s, 1 * s, -14.6 * s); c.fill();
    c.fillStyle = '#FFFFFF'; c.beginPath(); const x = -10.5 * s, y = -2.2 * s, w = 21 * s, h = 5 * s, r = 2.5 * s; c.moveTo(x + r, y); c.lineTo(x + w - r, y); c.arc(x + w - r, y + r, r, -1.57, 1.57); c.lineTo(x + r, y + h); c.arc(x + r, y + r, r, 1.57, 4.71); c.fill();
    c.beginPath(); c.arc(13.8 * s, -4.4 * s, 3 * s, 0, TAU); c.fill();
    c.fillStyle = 'rgba(160,190,220,.35)'; c.beginPath(); c.ellipse(0, 1.4 * s, 9 * s, 1.3 * s, 0, 0, TAU); c.fill();
  },
  party(c, s, v) {
    const [a, b] = BALLOONS[v % BALLOONS.length]; c.rotate(-0.28);
    c.save(); c.beginPath(); c.moveTo(-7.5 * s, 0); c.lineTo(0, -17 * s); c.lineTo(7.5 * s, 0); c.closePath(); c.fillStyle = a; c.fill(); c.clip();
    c.strokeStyle = b; c.lineWidth = 2.2 * s; for (let i = -3; i < 5; i++) { c.beginPath(); c.moveTo(-10 * s, -i * 5 * s); c.lineTo(10 * s, -i * 5 * s - 7 * s); c.stroke(); }
    c.restore();
    c.fillStyle = '#FFE27A'; c.beginPath(); c.arc(0, -17.5 * s, 2.6 * s, 0, TAU); c.fill();
    c.fillStyle = '#FFFFFF'; c.beginPath(); c.ellipse(0, 0, 8.2 * s, 1.6 * s, 0, 0, TAU); c.fill();
  },
};
function flame(c, x, y, h, t, seed) {
  const fl = 1 + 0.16 * Math.sin(t * 0.021 + seed * 2.1) + 0.08 * Math.sin(t * 0.047 + seed), sw = 0.5 * Math.sin(t * 0.013 + seed * 1.7);
  const g = c.createRadialGradient(x, y - h * 0.5, 0.5, x, y - h * 0.5, h * 4.2); g.addColorStop(0, 'rgba(255,170,70,.2)'); g.addColorStop(1, 'rgba(255,170,70,0)'); c.fillStyle = g; c.fillRect(x - h * 4.5, y - h * 5, h * 9, h * 9);
  c.fillStyle = '#FF9A3D'; c.beginPath(); c.moveTo(x, y); c.bezierCurveTo(x + h * 0.55, y - h * 0.2, x + h * 0.35, y - h * 0.8 * fl, x + sw, y - h * 1.25 * fl); c.bezierCurveTo(x - h * 0.35, y - h * 0.8 * fl, x - h * 0.55, y - h * 0.2, x, y); c.fill();
  c.fillStyle = '#FFF3C4'; c.beginPath(); c.ellipse(x, y - h * 0.34, h * 0.2, h * 0.36 * fl, 0, 0, TAU); c.fill();
}
function candle(c, x, y, h, lit, t, seed) {
  c.fillStyle = '#F6F2E4'; c.fillRect(x - 1.25, y - h, 2.5, h); c.fillStyle = 'rgba(0,0,0,.18)'; c.fillRect(x + 0.35, y - h, 0.9, h);
  c.fillStyle = '#3A2A1A'; c.fillRect(x - 0.3, y - h - 1.4, 0.6, 1.4);
  if (lit) flame(c, x, y - h - 1, 4.2, t, seed);
}
function flower(c, x, y, r, kind) {
  if (kind === 0) { c.fillStyle = '#FFFFFF'; for (let i = 0; i < 7; i++) { const a = (i / 7) * TAU; c.beginPath(); c.ellipse(x + Math.cos(a) * r * 0.62, y + Math.sin(a) * r * 0.62, r * 0.5, r * 0.26, a, 0, TAU); c.fill(); } c.fillStyle = '#F2B632'; c.beginPath(); c.arc(x, y, r * 0.36, 0, TAU); c.fill(); }
  else if (kind === 1) { c.fillStyle = '#5B8DEF'; for (let i = 0; i < 8; i++) { const a = (i / 8) * TAU; c.beginPath(); c.moveTo(x, y); c.lineTo(x + Math.cos(a - 0.22) * r, y + Math.sin(a - 0.22) * r); c.lineTo(x + Math.cos(a + 0.22) * r, y + Math.sin(a + 0.22) * r); c.fill(); } c.fillStyle = '#2E3E8F'; c.beginPath(); c.arc(x, y, r * 0.28, 0, TAU); c.fill(); }
  else if (kind === 2) { c.fillStyle = '#F08AB0'; for (const [dx, dy] of [[0, 0], [-0.45, 0.2], [0.45, 0.2], [0, -0.45], [-0.3, -0.25], [0.3, -0.25]]) { c.beginPath(); c.arc(x + dx * r, y + dy * r, r * 0.42, 0, TAU); c.fill(); } c.fillStyle = '#FBD0DF'; c.beginPath(); c.arc(x - r * 0.1, y - r * 0.2, r * 0.25, 0, TAU); c.fill(); }
  else { c.fillStyle = '#FFE27A'; for (let i = 0; i < 5; i++) { const a = (i / 5) * TAU - 1.57; c.beginPath(); c.arc(x + Math.cos(a) * r * 0.5, y + Math.sin(a) * r * 0.5, r * 0.42, 0, TAU); c.fill(); } c.fillStyle = '#E8A23A'; c.beginPath(); c.arc(x, y, r * 0.26, 0, TAU); c.fill(); }
}
function leafDab(c, x, y, r, a, col) { c.fillStyle = col; c.beginPath(); c.ellipse(x, y, r, r * 0.42, a, 0, TAU); c.fill(); }

class Component extends DCLogic {
  state = { on: true, toast: true, theme: null };
  flakes = []; fx = []; bodies = []; balloons = []; sitters = []; piles = new Map(); items = new Map(); ledges = []; frame = 0; off = { x: 0, y: 0 }; raf = 0; last = 0; time = 0;
  web = 0; swing = 0; swingV = 0; flare = 0; nextFw = 1200; nextBl = 0; out = new Map(); bl = new Map(); q = []; ws = []; bulbs = []; spider = { len: 0, want: 1, hide: 0, u: 0.67 };

  componentDidMount() { this.alive = true; this.loop = this.loop.bind(this); this.raf = requestAnimationFrame(this.loop); }
  componentWillUnmount() { this.alive = false; cancelAnimationFrame(this.raf); if (this.unDrag) this.unDrag(); }

  key() { if (this.state.theme) return this.state.theme; const p = (this.props || {}).holiday; return ORDER.find((o) => THEMES[o].name === p) || 'winter'; }
  th() { return THEMES[this.key()]; }
  cfg() { const p = this.props || {}; return { k: ({ Light: 0.5, Steady: 1, Heavy: 1.7 })[p.amount] || 1, settles: p.settles !== false, wind: p.wind === 'Still' ? 0 : 1 }; }
  reset() {
    this.flakes = []; this.fx = []; this.bodies = []; this.balloons = []; this.sitters = []; this.sitInit = false;
    this.piles.forEach((p) => p.fill(0)); this.items.forEach((a) => { a.length = 0; });
    this.web = 0; this.swing = 0; this.swingV = 0; this.flare = 0; this.out.clear(); this.bl.clear(); this.q = []; this.bulbs = []; this.primed = false; this.nextFw = 500; this.nextBl = 0;
    this.ws = Array.from({ length: 20 }, () => Math.random()); this.spider = { len: 0, want: 1, hide: 0, u: rnd(0.42, 0.9) };
  }
  find() {
    if (this.root && this.root.isConnected) return true;
    const r = (this.doc || document).querySelector('.snowroot');
    if (!r) return false;
    this.root = r; this.doc = r.ownerDocument; return true;
  }
  els() {
    if (!this.find()) return false;
    if (!this.win || !this.win.isConnected) {
      this.win = this.root.querySelector('.snowwin'); this.cv = null;
      if (this.win) {
        this.place();
        this.win.addEventListener('pointermove', (e) => this.brush(e));
        const bar = this.win.querySelector('.tbar');
        if (bar) bar.addEventListener('pointerdown', (e) => { if (!e.target.closest('button')) this.dragStart(e); });
      }
    }
    if (!this.cv || !this.cv.isConnected) { this.cv = this.root.querySelector('.snowc'); this.ctx = null; this.measured = 0; }
    return !!(this.win && this.cv);
  }
  size() {
    const w = this.win.offsetWidth, h = this.win.offsetHeight, d = Math.min(2, window.devicePixelRatio || 1);
    if (this.cv.width !== Math.round(w * d)) { this.cv.width = Math.round(w * d); this.cv.height = Math.round(h * d); }
    this.W = w; this.H = h; this.dpr = d; this.ctx = this.cv.getContext('2d'); this.ctx.setTransform(d, 0, 0, d, 0, 0);
  }
  measure() {
    const wr = this.win.getBoundingClientRect(), k = wr.width / this.win.offsetWidth || 1, out = [];
    this.win.querySelectorAll('[data-ledge]').forEach((el, i) => {
      const r = el.getBoundingClientRect(), kind = el.getAttribute('data-kind') || '';
      const x = (r.left - wr.left) / k, y = (r.top - wr.top) / k, w = r.width / k, hh = r.height / k;
      const rad = kind === 'round' ? w / 2 : kind === 'sq' ? 12 : 8, n = Math.max(2, Math.round(w / 2));
      let p = this.piles.get(i);
      if (!p || p.length !== n) { p = new Float32Array(n); this.piles.set(i, p); }
      if (!this.items.has(i)) this.items.set(i, []);
      out.push({ i, x, y, w, hh, n, max: +el.getAttribute('data-ledge') || 6, rad, round: kind === 'round', sq: kind === 'sq', wide: w >= 200, h: p, it: this.items.get(i) });
    });
    this.ledges = out; this.measured = this.frame;
    this.widest = out.reduce((a, l) => (!a || l.w > a.w ? l : a), null);
    this.sideL = out.find((l) => l.wide && l.x < 300) || this.widest;
  }
  L(i) { return this.ledges.find((l) => l.i === i); }
  later(ms, fn) { this.q.push({ ms, fn }); }
  dipAt(l, px) { const r = l.rad, d = px < r ? r - px : px > l.w - r ? px - (l.w - r) : 0; return d ? r - Math.sqrt(Math.max(0, r * r - d * d)) : 0; }
  dip(l, c) { return this.dipAt(l, (c + 0.5) * (l.w / l.n)); }
  cap(l, c) { const t = (c + 0.5) / l.n, e = Math.min(t, 1 - t) * l.w; return l.max * Math.min(1, e / (l.round ? l.w * 0.42 : 10)); }
  surf(l, c, up) { return up ? l.y + l.hh - this.dip(l, c) + l.h[c] : l.y + this.dip(l, c) - l.h[c]; }
  firePos() { const l = this.sideL; return l ? { x: l.x + l.w * 0.5, y: l.y } : { x: 200, y: 500 }; }

  initSitters() {
    const kind = this.th().sit; this.sitInit = true; if (!kind) return;
    if (kind === 'santa' || kind === 'party') { for (const l of this.ledges) if (l.round && l.w >= 26) this.sitters.push({ li: l.i, px: l.w / 2, kind, v: Math.floor(Math.random() * 15), s: l.w / 36, tilt: rnd(-0.2, 0.2), on: true, born: -1e6, wob: 0, re: 0 }); return; }
    const n = kind === 'egg' ? 6 + Math.floor(Math.random() * 4) : 3 + Math.floor(Math.random() * 2);
    for (let j = 0; j < n; j++) { const s = { kind, on: true, born: -1e6, wob: 0, re: 0 }; if (this.placeSitter(s)) this.sitters.push(s); }
  }
  placeSitter(s) {
    const wide = this.ledges.filter((l) => l.wide); if (!wide.length) return false;
    let tot = 0; for (const l of wide) tot += l.w;
    for (let k = 0; k < 14; k++) {
      let p = Math.random() * tot, l = wide[0]; for (const c of wide) { p -= c.w; if (p <= 0) { l = c; break; } }
      const px = rnd(18, l.w - 18);
      if (this.sitters.some((o) => o !== s && o.on && o.li === l.i && Math.abs(o.px - px) < 28)) continue;
      s.li = l.i; s.px = px; s.v = Math.floor(Math.random() * 15); s.s = s.kind === 'egg' ? rnd(1.15, 1.65) : rnd(1.15, 1.75); s.tilt = s.kind === 'egg' ? rnd(-0.24, 0.24) : rnd(-0.07, 0.07);
      return true;
    }
    return false;
  }
  drop(s, dir) {
    s.pending = false; if (!s.on) return; const p = this.sitPos(s); if (!p) return;
    s.on = false; s.re = rnd(2600, 6200);
    this.bodies.push({ kind: s.kind, v: s.v, s: s.s, x: p.x, y: p.y, vx: dir * rnd(0.5, 1.4) + rnd(-0.5, 0.5), vy: -rnd(1.5, 3.4), rot: s.tilt || 0, vr: (dir > 0 ? 1 : -1) * rnd(0.08, 0.2) });
  }
  // ---- Lucia: every candle is its own thing
  candles(l) {
    const R = l.w / 2, cx = l.x + R, cy = l.y + R, s = l.w / 36, as = l.w >= 34 ? [-2.3, -1.94, -1.57, -1.2, -0.84] : [-2.1, -1.57, -1.04];
    return as.map((a, j) => ({ key: 'c' + l.i + ':' + j, x: cx + Math.cos(a) * (R + 0.6), y: cy + Math.sin(a) * (R + 0.6), h: (7.5 - Math.abs(a + 1.57) * 1.6) * s, seed: l.i * 3 + j }));
  }
  archCandles() { const l = this.widest; if (!l) return []; const x = l.x + l.w - 86; return [-3, -2, -1, 0, 1, 2, 3].map((i) => ({ key: 'a' + i, x: x + i * 7.6, y: l.y - 15 + Math.abs(i) * 4 + 0.5, h: 6, seed: 40 + i })); }
  allCandles() { let o = this.archCandles(); for (const l of this.ledges) if (l.round && l.w >= 26) o = o.concat(this.candles(l)); return o; }
  snuff(cd, dir) {
    if (this.out.has(cd.key)) return; this.out.set(cd.key, rnd(1800, 6000));
    for (let k = 0; k < 4; k++) this.fx.push({ x: cd.x + rnd(-1, 1), y: cd.y - cd.h - 3, vx: dir * 0.12 + rnd(-0.15, 0.15), vy: -rnd(0.3, 0.8), life: rnd(600, 1300), max: 1300, col: '#5C636E', r: rnd(1, 1.9), a: 0.6 });
  }
  // ---- Midsommar: every flower is its own thing
  blooms(l) {
    let a = this.bl.get(l.i); if (a) return a; a = [];
    const mk = () => ({ kind: Math.floor(Math.random() * 4), r: rnd(2.2, 3.3), g: 1, rate: rnd(2800, 7000), ph: Math.random() * TAU });
    if (l.round && l.w >= 26) { const n = l.w >= 34 ? 9 : 7; for (let i = 0; i < n; i++) a.push({ ...mk(), a: -2.62 + (i / (n - 1)) * 2.1 + rnd(-0.07, 0.07), d: rnd(0.3, 1.9), r: rnd(2.2, 3.1) * (l.w / 36) }); }
    else if (l.wide) { const n = Math.floor(l.w / 15); for (let j = 0; j < n; j++) a.push({ ...mk(), px: 10 + (j + rnd(0.1, 0.9)) * ((l.w - 20) / n), h: rnd(4.5, 11.5), lean: rnd(-1.4, 1.4), leaf: Math.random() < 0.4 }); }
    this.bl.set(l.i, a); return a;
  }
  bloomPos(l, f, t) {
    if (l.round) { const R = l.w / 2; return [l.x + R + Math.cos(f.a) * (R + f.d), l.y + R + Math.sin(f.a) * (R + f.d)]; }
    return [l.x + f.px + f.lean + Math.sin(t * 0.0015 + f.ph) * 0.6, l.y + this.dipAt(l, f.px) - f.h];
  }
  shed(l, f, dir) {
    if (f.g < 0.6) return; const [x, y] = this.bloomPos(l, f, this.time), P = this.th().types[0], col = [['#FFFFFF', '#FFFFFF'], ['#7FB6F2', '#C4DEFA'], ['#F5A3BE', '#FCD3E0'], ['#FFE27A', '#FFF6C9']][f.kind];
    for (let k = 0; k < 4; k++) this.flakes.push({ t: P, x: x + rnd(-2, 2), y: y + rnd(-2, 2), r: rnd(2.2, 3.2), z: 1, vx: dir * rnd(0.3, 1.2) + rnd(-0.9, 0.9), vy: -rnd(0.6, 2.2), ph: 0, sw: 1, a: 1, col, rot: Math.random() * TAU, rot0: 0, vr: rnd(-0.2, 0.2), spin: 0, vs: 0, loose: 1 });
    f.g = 0; f.kind = Math.floor(Math.random() * 4); f.rate = rnd(2800, 7000);
  }
  sitPos(s) {
    const l = this.L(s.li); if (!l) return null;
    if (s.kind === 'santa' || s.kind === 'party') { const R = l.w / 2, a = -1.92 + (s.tilt || 0) * 0.6; return { x: l.x + R + Math.cos(a) * R * 0.86, y: l.y + R + Math.sin(a) * R * 0.86 }; }
    return { x: l.x + s.px, y: l.y + this.dipAt(l, s.px) };
  }

  spawn(start) {
    const th = this.th(); let tw = 0; for (const t of th.types) tw += t.w;
    let p = Math.random() * tw, t = th.types[0]; for (const c of th.types) { p -= c.w; if (p <= 0) { t = c; break; } }
    const z = rnd(0.72, 1.2), r = rnd(t.size[0], t.size[1]) * (t.shape === 'dot' ? 1 : z), sp = (0.35 + Math.min(r, 2.5) * 0.38 + Math.random() * 0.25) * (t.slow || 1) * (t.shape === 'dot' ? 1 : z);
    let x = Math.random() * (this.W + 80) - 40, y = start ? Math.random() * this.H : t.dir > 0 ? -12 - Math.random() * 30 : this.H + 12 + Math.random() * 30;
    if (t.shape === 'ember') { const fp = this.firePos(); if (Math.random() < 0.7) { x = fp.x + rnd(-16, 16); y = start ? fp.y - Math.random() * fp.y : fp.y - 8; } }
    return { t, x, y, r, z, vy: sp * t.dir, vx: 0, ph: Math.random() * TAU, sw: 0.5 + Math.random() * 0.6, a: rnd(t.alpha[0], t.alpha[1]) * (t.shape === 'dot' ? 1 : 0.75 + 0.25 * z), col: pick(t.cols), rot: Math.random() * TAU, rot0: rnd(-0.5, 0.5), vr: 0, spin: Math.random() * TAU, vs: rnd(0.12, 0.3) * (Math.random() < 0.5 ? -1 : 1), loose: 0 };
  }
  land(f, py) {
    const th = this.th(), up = f.t.dir < 0;
    for (const l of this.ledges) {
      if (f.x < l.x || f.x >= l.x + l.w) continue;
      const c = Math.min(l.n - 1, Math.floor((f.x - l.x) / (l.w / l.n)));
      if (th.pile) {
        const s = this.surf(l, c, up);
        if (!(up ? py >= s && f.y <= s : py <= s && f.y >= s) || Math.abs(f.y - py) > 12) continue;
        if (l.h[c] >= this.cap(l, c)) return Math.random() < 0.5 ? 2 : 0;
        for (const [d, wgt] of [[0, 0.34], [-1, 0.2], [1, 0.2], [-2, 0.1], [2, 0.1]]) { const j = c + d; if (j >= 0 && j < l.n) l.h[j] = Math.min(this.cap(l, j), l.h[j] + f.r * 0.9 * wgt); }
        return 1;
      }
      const top = l.y + this.dip(l, c);
      if (!(py <= top && f.y >= top) || f.y - py > 12) continue;
      const inset = l.round ? l.w * 0.22 : 6;
      if (f.x < l.x + inset || f.x > l.x + l.w - inset) return 0;
      if ((th.crowns || th.sit === 'santa' || th.sit === 'party') && l.round) return 0;
      if (l.it.length >= Math.max(1, Math.floor(l.w / (f.r * 2.2))) || Math.random() < 0.3) return 0;
      l.it.push({ x: f.x - l.x, t: f.t, r: f.r, col: f.col, rot: rnd(-0.45, 0.45) + (Math.random() < 0.5 ? 3.14 : 0) + (f.t.shape === 'maple' || f.t.shape === 'birch' || f.t.shape === 'rose' ? 1.57 : 0), a: 1, spin: Math.random() < 0.5 ? 0 : 3.14, ph: f.ph });
      return 1;
    }
    return 0;
  }
  step(dt, cfg) {
    const th = this.th(), t = this.time = this.time + dt, wind = cfg.wind * (0.25 + 0.2 * Math.sin(t * 0.0004)), k = dt / 16.7, on = this.state.on;
    const want = on ? Math.round(th.n * cfg.k) : 0;
    let live = 0; for (const f of this.flakes) if (!f.loose) live++;
    while (live < want && this.flakes.length < 900) { this.flakes.push(this.spawn(!this.primed)); live++; }
    for (let i = this.flakes.length - 1; i >= 0; i--) {
      const f = this.flakes[i], py = f.y, m = f.t.motion;
      if (f.loose) { f.vy += 0.14 * k * (th.pile && f.t.dir < 0 ? -1 : 1); f.vx *= 0.985; f.x += f.vx * k; f.y += f.vy * k; f.rot += f.vr * k; f.spin += f.vs * k; }
      else if (m === 'flutter') { const a = t * 0.0021 * f.sw + f.ph, cs = Math.cos(a), sw = f.t.sway || 1; f.dx = wind * 0.6 + cs * 1.25 * sw; f.x += f.dx * k; f.y += f.vy * (0.5 + 0.5 * Math.abs(cs)) * k; f.rot = f.rot0 + Math.sin(a) * 0.85; }
      else if (m === 'tumble') { f.dx = wind + Math.sin(t * 0.003 * f.sw + f.ph) * 0.55; f.x += f.dx * k; f.y += f.vy * k; f.spin += f.vs * k; f.rot += 0.01 * k; }
      else if (m === 'rise') { f.dx = wind * 0.5 + Math.sin(t * 0.0016 * f.sw + f.ph) * 0.5; f.x += f.dx * k; f.y += f.vy * k; f.rot = Math.sin(t * 0.0016 * f.sw + f.ph) * 0.2; }
      else { f.x += (wind + Math.sin(t * 0.0012 * f.sw + f.ph) * 0.35) * k; f.y += f.vy * k; }
      let dead = f.y > this.H + 40 || f.y < -44 || f.x < -60 || f.x > this.W + 60;
      if (f.t.shape === 'ember' && f.y < this.H * 0.12) dead = true;
      if (!dead && cfg.settles && f.t.settle && !f.loose && this.land(f, py) === 1) dead = true;
      if (dead) { if (f.loose || live > want) { this.flakes.splice(i, 1); if (!f.loose) live--; } else this.flakes[i] = this.spawn(false); }
    }
    for (let i = this.fx.length - 1; i >= 0; i--) {
      const p = this.fx[i]; p.life -= dt;
      if (p.life <= 0) { this.fx.splice(i, 1); if (p.rocket) this.burst(p.x, p.y); continue; }
      p.px = p.x; p.py = p.y; p.vy += (p.g || 0) * k; p.x += p.vx * k; p.y += p.vy * k; const d = Math.pow(p.drag || 0.985, k); p.vx *= d; if (p.drag) p.vy *= d;
    }
    for (let i = this.bodies.length - 1; i >= 0; i--) { const b = this.bodies[i]; b.vy += 0.2 * k; b.x += b.vx * k; b.y += b.vy * k; b.rot += b.vr * k; if (b.y > this.H + 40) this.bodies.splice(i, 1); }
    for (let i = this.q.length - 1; i >= 0; i--) { const e = this.q[i]; if ((e.ms -= dt) <= 0) { this.q.splice(i, 1); e.fn(); } }
    for (const s of this.sitters) {
      s.wob *= Math.pow(0.96, k);
      if (!s.on && (s.re -= dt) <= 0) {
        if (s.kind === 'egg' || s.kind === 'pumpkin') { if (!this.placeSitter(s)) { s.re = 700; continue; } } else { s.v = Math.floor(Math.random() * 15); s.tilt = rnd(-0.2, 0.2); }
        s.on = true; s.born = t;
      }
    }
    if (th.fireworks && on && (this.nextFw -= dt) <= 0) { this.nextFw = rnd(900, 2400); this.fx.push({ rocket: true, x: rnd(this.W * 0.14, this.W * 0.86), y: this.H + 4, vx: rnd(-0.5, 0.5), vy: -rnd(7.5, 9.5), g: 0.11, life: rnd(620, 820), max: 800, col: '#FFE9A8', r: 1.3, trail: true }); }
    if (th.balloons && on) this.stepBalloons(dt, k, t);
    if (th.webs) { this.web = Math.min(1, this.web + dt / 9000); const sp = this.spider; if (sp.hide > 0) { sp.hide -= dt; sp.len += (0 - sp.len) * Math.min(1, 0.2 * k); if (sp.hide <= 0) sp.u = rnd(0.42, 0.9); } else sp.len += (sp.want - sp.len) * Math.min(1, 0.02 * k); }
    if (th.bloom) for (const l of this.ledges) for (const f of this.blooms(l)) if (f.g < 1) f.g = Math.min(1, f.g + dt / f.rate);
    this.swingV += (-this.swing * 0.02 - this.swingV * 0.035) * k; this.swing += this.swingV * k;
    this.flare *= Math.pow(0.975, k);
    this.out.forEach((ms, id) => { if (ms - dt <= 0) this.out.delete(id); else this.out.set(id, ms - dt); });
  }
  burst(x, y) {
    const col = pick([['#FFD16A', '#FFF3C4'], ['#8CC4F0', '#E6F3FD'], ['#FF8FA8', '#FFE1E8'], ['#9BF0A8', '#EAFBEC'], ['#E0D0FF', '#FFFFFF']]), willow = Math.random() < 0.35, n = willow ? 46 : 64;
    this.fx.push({ x, y, vx: 0, vy: 0, life: 260, max: 260, col: col[1], r: 46, flash: true });
    for (let i = 0; i < n; i++) { const a = (i / n) * TAU + rnd(-0.05, 0.05), v = (i % 2 ? 1 : 0.62) * rnd(3.4, 4.2) * (willow ? 0.8 : 1); this.fx.push({ x, y, px: x, py: y, vx: Math.cos(a) * v, vy: Math.sin(a) * v, g: willow ? 0.06 : 0.03, drag: willow ? 0.972 : 0.955, life: rnd(900, 1300) * (willow ? 1.4 : 1), max: willow ? 1800 : 1300, col: i % 5 === 0 ? col[1] : col[0], r: rnd(1, 1.7), trail: true }); }
  }
  stepBalloons(dt, k, t) {
    const B = this.balloons, top = 37;
    if (B.length < 10 && (this.nextBl -= dt) <= 0) { this.nextBl = this.primed ? rnd(700, 1500) : 0; const r = rnd(11, 14.5); B.push({ x: rnd(90, this.W - 30), y: this.primed ? this.H + 30 : rnd(60, this.H), r, col: pick(BALLOONS), vx: 0, vy: -1, ph: Math.random() * TAU }); }
    for (const b of B) { b.vy += (-1.5 - b.vy) * 0.03 * k; b.vx *= Math.pow(0.95, k); b.x += (b.vx + Math.sin(t * 0.0011 + b.ph) * 0.12) * k; b.y += b.vy * k; }
    for (let it = 0; it < 2; it++) for (let i = 0; i < B.length; i++) {
      const a = B[i];
      for (let j = i + 1; j < B.length; j++) { const b = B[j], dx = b.x - a.x, dy = (b.y - a.y) * 0.85, d = Math.hypot(dx, dy) || 0.01, min = (a.r + b.r) * 0.86; if (d < min) { const p = (min - d) / 2, ux = dx / d, uy = dy / d; a.x -= ux * p; b.x += ux * p; a.y -= uy * p; b.y += uy * p; } }
      const cy = top + a.r * 1.12; if (a.y < cy) { a.y = cy; if (a.vy < 0) a.vy *= -0.2; }
      if (a.x < 64 + a.r) a.x = 64 + a.r; if (a.x > this.W - a.r) a.x = this.W - a.r;
    }
  }
  pop(i) {
    const b = this.balloons[i]; if (!b) return; this.balloons.splice(i, 1); this.nextBl = Math.max(this.nextBl, 900);
    const T = this.th().types[0];
    for (let k = 0; k < 16; k++) { const a = Math.random() * TAU, v = rnd(1.5, 4); this.flakes.push({ t: T, x: b.x, y: b.y, r: rnd(2, 3.4), z: 1, vx: Math.cos(a) * v, vy: Math.sin(a) * v - 1, ph: 0, sw: 1, a: 1, col: Math.random() < 0.6 ? b.col : pick(T.cols), rot: Math.random() * TAU, rot0: 0, vr: rnd(-0.2, 0.2), spin: Math.random() * TAU, vs: rnd(-0.4, 0.4), loose: 1 }); }
    this.fx.push({ x: b.x, y: b.y, vx: 0, vy: 0, life: 160, max: 160, col: b.col[1], r: b.r * 1.5, flash: true });
  }

  drawPart(c, f, flat, t) {
    c.save(); c.translate(f.x, f.y); c.rotate(f.rot || 0); if (flat) c.scale(1, 0.58);
    c.fillStyle = f.col[0]; SHAPES[f.t.shape](c, f.r, f, t); c.restore();
  }
  crown(c, l, kind, t) {
    const R = l.w / 2, cx = l.x + R, cy = l.y + R, s = l.w / 36;
    const at = (a, d) => [cx + Math.cos(a) * (R + d), cy + Math.sin(a) * (R + d)];
    if (kind === 'lucia') {
      for (let i = 0; i <= 12; i++) { const a = -2.6 + (i / 12) * 2.06, [x, y] = at(a, -0.5); leafDab(c, x, y, 3.2 * s, a + 1.57 + (i % 2 ? 0.5 : -0.5), i % 3 ? '#2F7D4A' : '#3F9A5E'); }
      for (const a of [-2.35, -1.57, -0.8]) { const [x, y] = at(a, 0.2); c.fillStyle = '#D8283A'; c.beginPath(); c.arc(x, y + 1.2 * s, 1.1 * s, 0, TAU); c.fill(); }
      for (const cd of this.candles(l)) candle(c, cd.x, cd.y, cd.h, !this.out.has(cd.key), t, cd.seed);
    } else {
      const n = l.w >= 34 ? 9 : 7;
      for (let i = 0; i <= n * 2; i++) { const a = -2.75 + (i / (n * 2)) * 2.36, [x, y] = at(a, -0.4); leafDab(c, x, y, 3 * s, a + 1.57 + (i % 2 ? 0.6 : -0.6), i % 3 ? '#4FA35A' : '#7CCB7A'); }
      for (const f of this.blooms(l)) if (f.g > 0.06) { const [x, y] = this.bloomPos(l, f, t); flower(c, x, y, f.r * f.g, f.kind); }
    }
  }
  draw() {
    const c = this.ctx, th = this.th(), t = this.time, W = this.W, H = this.H, up = th.types[0].dir < 0;
    c.setTransform(this.dpr, 0, 0, this.dpr, 0, 0); c.clearRect(0, 0, W, H);
    if (!this.state.on) return;
    // ---- behind everything: glows
    if (th.fire) {
      const fp = this.firePos(), fl = 0.2 + 0.05 * Math.sin(t * 0.006) + 0.03 * Math.sin(t * 0.017) + this.flare * 0.25, g = c.createRadialGradient(fp.x, fp.y - 10, 4, fp.x, fp.y - 10, 300);
      g.addColorStop(0, 'rgba(255,140,60,' + fl.toFixed(3) + ')'); g.addColorStop(1, 'rgba(255,140,60,0)'); c.fillStyle = g; c.fillRect(fp.x - 300, fp.y - 310, 600, 600);
    }
    if (th.webs && this.web > 0.02) this.webs(c, t);
    if (th.lights) this.lights(c, t);
    // ---- on the ledges
    for (const l of this.ledges) {
      if (th.pile) {
        let any = false; for (let i = 0; i < l.n; i++) if (l.h[i] > 0.3) { any = true; break; }
        if (any) {
          const cw = l.w / l.n, raw = l.h, s = up ? -1 : 1, base = (i) => (up ? l.y + l.hh - this.dip(l, i) : l.y + this.dip(l, i));
          const sm = (i) => (raw[Math.max(0, i - 2)] + 2 * raw[Math.max(0, i - 1)] + 3 * raw[i] + 2 * raw[Math.min(l.n - 1, i + 1)] + raw[Math.min(l.n - 1, i + 2)]) / 9;
          c.beginPath(); c.moveTo(l.x, base(0) + 0.6 * s);
          for (let i = 0; i < l.n; i++) c.lineTo(l.x + (i + 0.5) * cw, base(i) - sm(i) * s);
          c.lineTo(l.x + l.w, base(l.n - 1) + 0.6 * s);
          for (let i = l.n - 1; i >= 0; i--) c.lineTo(l.x + (i + 0.5) * cw, base(i) + Math.min(1.2, sm(i)) * s);
          c.closePath();
          const by = up ? l.y + l.hh : l.y, g = c.createLinearGradient(0, by - l.max * s, 0, by + 2 * s); g.addColorStop(0, 'rgba(255,255,255,.96)'); g.addColorStop(1, 'rgba(196,216,236,.92)');
          c.fillStyle = g; c.shadowColor = 'rgba(140,196,240,.35)'; c.shadowBlur = 5; c.fill(); c.shadowBlur = 0;
        }
      }
      if (th.bloom && l.wide) for (const f of this.blooms(l)) {
        const x0 = l.x + f.px, y0 = l.y + this.dipAt(l, f.px), [x, y] = this.bloomPos(l, f, t);
        c.strokeStyle = '#4FA35A'; c.lineWidth = 1; c.beginPath(); c.moveTo(x0, y0); c.quadraticCurveTo(x0 + (x - x0) * 0.3, y0 - f.h * 0.5, x, y); c.stroke();
        if (f.leaf) leafDab(c, x0 + 1.6, y0 - f.h * 0.4, 2.2, -0.6, '#6FBF6A');
        if (f.g > 0.06) flower(c, x, y, f.r * f.g, f.kind); else { c.fillStyle = '#6FBF6A'; c.beginPath(); c.arc(x, y, 0.9, 0, TAU); c.fill(); }
      }
      if (!th.pile) for (const it of l.it) { c.globalAlpha = it.a; this.drawPart(c, { t: it.t, x: l.x + it.x, y: l.y + this.dipAt(l, it.x) - it.r * 0.3, r: it.r, rot: it.rot, col: it.col, spin: it.spin, ph: it.ph, vy: 0 }, true, 0); }
      c.globalAlpha = 1;
      if (th.crowns && l.round && l.w >= 26) this.crown(c, l, th.crowns, t);
    }
    if (th.arch && this.widest) this.arch(c, this.widest, t);
    if (th.fire) this.fire(c, t);
    for (const s of this.sitters) {
      if (!s.on) continue; const p = this.sitPos(s); if (!p) continue;
      const age = t - s.born, sc = age < 320 ? 0.3 + 0.7 * (1 - Math.pow(1 - age / 320, 3)) : 1;
      c.save(); c.translate(p.x, p.y); c.rotate((s.kind === 'egg' || s.kind === 'pumpkin' ? s.tilt || 0 : (s.tilt || 0) * 0.5) + Math.sin(t * 0.02 + s.v) * 0.35 * s.wob); c.scale(sc, sc); SIT[s.kind](c, s.s, s.v, t); c.restore();
    }
    // ---- in the air
    for (const f of this.flakes) {
      let a = f.a; if (f.t.shape === 'ember') a *= Math.max(0, Math.min(1, (f.y - H * 0.12) / (H * 0.4)));
      c.globalAlpha = a; this.drawPart(c, f, false, t);
    }
    c.globalAlpha = 1;
    for (const b of this.bodies) { c.save(); c.translate(b.x, b.y); c.rotate(b.rot); SIT[b.kind](c, b.s, b.v, t); c.restore(); }
    if (th.balloons) this.drawBalloons(c, t);
    if (th.webs) this.drawSpider(c, t);
    c.globalCompositeOperation = 'lighter';
    for (const p of this.fx) {
      const a = Math.min(1, p.life / (p.max * 0.5)) * (p.a || 1);
      if (p.flash) { const g = c.createRadialGradient(p.x, p.y, 0, p.x, p.y, p.r); g.addColorStop(0, 'rgba(255,255,255,' + (0.35 * a).toFixed(3) + ')'); g.addColorStop(1, 'rgba(255,255,255,0)'); c.fillStyle = g; c.fillRect(p.x - p.r, p.y - p.r, p.r * 2, p.r * 2); continue; }
      c.globalAlpha = a;
      if (p.trail) { c.strokeStyle = p.col; c.lineWidth = p.r; c.lineCap = 'round'; c.beginPath(); c.moveTo(p.x - p.vx * 3, p.y - p.vy * 3); c.lineTo(p.x, p.y); c.stroke(); }
      c.fillStyle = p.col; if (p.glow || p.trail) { c.shadowColor = p.col; c.shadowBlur = 7; } c.beginPath(); c.arc(p.x, p.y, p.r * (p.trail ? 0.8 : 1), 0, TAU); c.fill(); c.shadowBlur = 0;
    }
    c.globalCompositeOperation = 'source-over'; c.globalAlpha = 1;
  }
  lights(c, t) {
    const W = this.W, y0 = 37, span = 150, sw = this.swing * 10;
    c.strokeStyle = '#3A4450'; c.lineWidth = 1.2; c.beginPath();
    for (let x = 64; x < W; x += span) { const x1 = Math.min(W, x + span); c.moveTo(x, y0); c.quadraticCurveTo((x + x1) / 2 + sw * 2, y0 + 26, x1, y0); }
    c.stroke();
    let bi = 0;
    for (let x = 64; x < W; x += span) for (let j = 1; j <= 5; j++) {
      const x1 = Math.min(W, x + span), u = j / 6, bx = x + (x1 - x) * u + sw * 4 * u * (1 - u) * 2, by = y0 + 52 * u * (1 - u), col = BULBS[bi % BULBS.length], ph = Math.floor(t / 900) % 3, dark = this.out.has('b' + bi), tw = dark ? 0.06 : (bi + ph) % 3 === 0 ? 1 : 0.42 + 0.12 * Math.sin(t * 0.004 + bi), ang = sw * 0.03; this.bulbs[bi] = [bx, by + 6]; bi++;
      c.save(); c.translate(bx, by); c.rotate(ang);
      c.globalCompositeOperation = 'lighter'; const g = c.createRadialGradient(0, 6, 0, 0, 6, 20); g.addColorStop(0, col); g.addColorStop(1, 'rgba(0,0,0,0)'); c.globalAlpha = 0.34 * tw; c.fillStyle = g; c.fillRect(-20, -14, 40, 40); c.globalCompositeOperation = 'source-over';
      c.globalAlpha = 1; c.fillStyle = '#2A3038'; c.fillRect(-1.7, -0.5, 3.4, 3);
      c.globalAlpha = 0.55 + 0.45 * tw; c.fillStyle = col; c.beginPath(); c.moveTo(-2.6, 3); c.bezierCurveTo(-3.6, 6.5, -1.6, 10.5, 0, 11); c.bezierCurveTo(1.6, 10.5, 3.6, 6.5, 2.6, 3); c.closePath(); c.fill();
      c.globalAlpha = 0.7 * tw; c.fillStyle = '#FFFFFF'; c.beginPath(); c.ellipse(-0.9, 5.6, 0.6, 1.6, 0.2, 0, TAU); c.fill();
      c.restore();
    }
    c.globalAlpha = 1;
  }
  webs(c, t) {
    c.lineCap = 'round';
    for (const [ox, sx, big] of [[64, 1, 0.8], [this.W, -1, 1.15]]) {
      const R = 92 * this.web * big, oy = 36, n = 6, rad = (i) => R * (0.78 + (this.ws[(i + (sx > 0 ? 0 : 9)) % 20] || 0.5) * 0.42);
      c.strokeStyle = 'rgba(228,232,238,.34)'; c.lineWidth = 0.8; c.beginPath();
      for (let i = 0; i <= n; i++) { const a = (i / n) * 1.5708; c.moveTo(ox, oy); c.lineTo(ox + sx * Math.cos(a) * rad(i), oy + Math.sin(a) * rad(i)); }
      c.stroke();
      c.strokeStyle = 'rgba(228,232,238,.24)'; c.lineWidth = 0.6; c.beginPath();
      for (let j = 1; j <= 5; j++) for (let i = 0; i < n; i++) {
        const k = j / 5.4, a0 = (i / n) * 1.5708, a1 = ((i + 1) / n) * 1.5708, am = (a0 + a1) / 2, r0 = rad(i) * k, r1 = rad(i + 1) * k, rm = ((r0 + r1) / 2) * 0.8;
        c.moveTo(ox + sx * Math.cos(a0) * r0, oy + Math.sin(a0) * r0); c.quadraticCurveTo(ox + sx * Math.cos(am) * rm, oy + Math.sin(am) * rm, ox + sx * Math.cos(a1) * r1, oy + Math.sin(a1) * r1);
      }
      c.stroke();
    }
  }
  spiderPos(t) { const x = this.W * this.spider.u + this.swing * 14, len = (78 + 14 * Math.sin(t * 0.0009)) * this.spider.len * this.web; return { x, y: 36 + len, len }; }
  drawSpider(c, t) {
    const p = this.spiderPos(t); if (p.len < 3) return;
    c.strokeStyle = 'rgba(228,232,238,.4)'; c.lineWidth = 0.6; c.beginPath(); c.moveTo(this.W * this.spider.u, 36); c.lineTo(p.x, p.y - 3); c.stroke();
    c.strokeStyle = '#C9CED6'; c.lineWidth = 0.9; c.lineCap = 'round'; c.beginPath();
    for (const sx of [-1, 1]) for (let i = 0; i < 4; i++) { const a = -0.9 + i * 0.6 + Math.sin(t * 0.006 + i) * 0.08; c.moveTo(p.x + sx * 1.5, p.y); c.quadraticCurveTo(p.x + sx * (5 + i * 0.4), p.y - 3 + i * 1.6 - 2, p.x + sx * (6.5 + (i === 1 || i === 2 ? 1 : 0)), p.y + Math.sin(a) * 6 + 1); }
    c.stroke();
    c.fillStyle = '#C9CED6'; c.beginPath(); c.ellipse(p.x, p.y + 2.2, 3.1, 3.7, 0, 0, TAU); c.fill(); c.beginPath(); c.arc(p.x, p.y - 2, 2, 0, TAU); c.fill();
    c.fillStyle = '#0B0D10'; c.beginPath(); c.arc(p.x - 0.8, p.y - 2.3, 0.45, 0, TAU); c.arc(p.x + 0.8, p.y - 2.3, 0.45, 0, TAU); c.fill();
  }
  arch(c, l, t) {
    const x = l.x + l.w - 86, y = l.y;
    c.fillStyle = '#C9A26B'; c.beginPath(); c.moveTo(x - 27, y); c.lineTo(x - 27, y - 3); c.lineTo(x, y - 15); c.lineTo(x + 27, y - 3); c.lineTo(x + 27, y); c.closePath(); c.fill();
    c.fillStyle = '#A8824E'; c.fillRect(x - 29, y - 2.5, 58, 2.5);
    c.fillStyle = '#0D1014'; c.beginPath(); c.moveTo(x - 20, y - 2.5); c.lineTo(x, y - 11.5); c.lineTo(x + 20, y - 2.5); c.closePath(); c.fill();
    for (const cd of this.archCandles()) candle(c, cd.x, cd.y, cd.h, !this.out.has(cd.key), t, cd.seed);
  }
  fire(c, t) {
    const fp = this.firePos(), x = fp.x, y = fp.y, big = 1 + this.flare * 0.7, Z = 1.7;
    c.save(); c.translate(x, y); c.scale(Z, Z); c.translate(-x, -y);
    c.lineCap = 'round'; c.strokeStyle = '#5A3A22'; c.lineWidth = 4.5; c.beginPath(); c.moveTo(x - 17, y - 2.5); c.lineTo(x + 13, y - 7); c.moveTo(x + 17, y - 2.5); c.lineTo(x - 13, y - 7); c.stroke();
    c.strokeStyle = '#7A5230'; c.lineWidth = 1.2; c.beginPath(); c.moveTo(x - 16, y - 3.6); c.lineTo(x + 11, y - 7.8); c.stroke();
    c.globalCompositeOperation = 'lighter';
    for (const [sc, col] of [[1, 'rgba(255,84,40,.6)'], [0.74, 'rgba(255,150,50,.72)'], [0.44, 'rgba(255,232,150,.9)']]) {
      c.fillStyle = col;
      for (let i = 0; i < 5; i++) {
        const bx = x + (i - 2) * 6.2 * sc, w = (6.5 - Math.abs(i - 2) * 1.1) * sc, h = (30 - Math.abs(i - 2) * 8) * sc * big * (0.72 + 0.28 * Math.sin(t * (0.009 + i * 0.0023) + i * 1.9) + 0.12 * Math.sin(t * 0.031 + i)), sw = Math.sin(t * 0.007 + i * 1.3) * 3 * sc;
        c.beginPath(); c.moveTo(bx - w, y - 4); c.bezierCurveTo(bx - w * 1.1, y - 4 - h * 0.45, bx + sw - w * 0.2, y - 4 - h * 0.7, bx + sw, y - 4 - h); c.bezierCurveTo(bx + sw + w * 0.3, y - 4 - h * 0.6, bx + w * 1.1, y - 4 - h * 0.4, bx + w, y - 4); c.closePath(); c.fill();
      }
    }
    c.globalCompositeOperation = 'source-over'; c.restore();
  }
  drawBalloons(c, t) {
    for (const b of this.balloons) {
      const sw = Math.sin(t * 0.002 + b.ph) * 3;
      c.strokeStyle = 'rgba(228,232,238,.45)'; c.lineWidth = 0.7; c.beginPath(); c.moveTo(b.x, b.y + b.r * 1.22); c.bezierCurveTo(b.x + 4 + sw, b.y + b.r * 1.22 + 12, b.x - 4 + sw, b.y + b.r * 1.22 + 24, b.x + sw * 0.6, b.y + b.r * 1.22 + 36); c.stroke();
      c.globalAlpha = 0.93; c.fillStyle = b.col[0]; c.beginPath(); c.ellipse(b.x, b.y, b.r * 0.86, b.r * 1.1, 0, 0, TAU); c.fill();
      c.beginPath(); c.moveTo(b.x - 2.4, b.y + b.r * 1.3); c.lineTo(b.x, b.y + b.r * 1.05); c.lineTo(b.x + 2.4, b.y + b.r * 1.3); c.closePath(); c.fill();
      c.fillStyle = 'rgba(0,0,0,.16)'; c.beginPath(); c.ellipse(b.x + b.r * 0.22, b.y + b.r * 0.25, b.r * 0.62, b.r * 0.8, 0, 0, TAU); c.fill();
      c.globalAlpha = 0.8; c.fillStyle = b.col[1]; c.beginPath(); c.ellipse(b.x - b.r * 0.34, b.y - b.r * 0.46, b.r * 0.16, b.r * 0.32, 0.5, 0, TAU); c.fill(); c.globalAlpha = 1;
    }
  }
  loop(now) {
    if (!this.alive) return;
    this.raf = requestAnimationFrame(this.loop);
    if (!this.els()) return;
    this.frame++;
    if (!this.ctx || this.frame % 120 === 0) this.size();
    if (!this.measured || this.frame - this.measured > 45) this.measure();
    const dt = Math.min(50, now - (this.last || now)); this.last = now;
    const cfg = this.cfg();
    if (this.key() !== this.was) { this.was = this.key(); this.reset(); }
    if (!this.sitInit && this.ledges.length) this.initSitters();
    if (!this.primed) { this.ff(700); this.primed = true; this.fx = []; }
    this.step(dt || 16.7, cfg);
    if (!cfg.settles) for (const l of this.ledges) { l.h.fill(0); l.it.length = 0; }
    this.draw();
  }
  ff(n) { const cfg = this.cfg(); for (let i = 0; i < n; i++) this.step(16.7, cfg); }

  // knock things off: part is 0..1 of what sits on each ledge, dir is the push in px per frame, near limits it to a spot
  knock(part, dir, near) {
    const th = this.th(), up = th.types[0].dir < 0, T0 = th.types[0], t = this.time;
    const loose = (o) => this.flakes.push({ z: 1, ph: 0, sw: 1, a: 1, rot0: 0, spin: Math.random() * TAU, vs: rnd(-0.35, 0.35), vr: rnd(-0.22, 0.22), rot: Math.random() * TAU, loose: 1, ...o });
    for (const l of this.ledges) {
      const edge = up ? l.y + l.hh : l.y;
      if (near && (near.x < l.x - 16 || near.x > l.x + l.w + 16 || near.y < edge - 26 || near.y > edge + 22)) continue;
      if (th.pile) {
        const cw = l.w / l.n;
        for (let i = 0; i < l.n; i++) {
          if (l.h[i] < 0.4) continue;
          const x = l.x + (i + 0.5) * cw;
          if (near && Math.abs(x - near.x) > 16) continue;
          const take = l.h[i] * part, y0 = this.surf(l, i, up); l.h[i] -= take;
          for (let k = 0; k < Math.ceil(take / 1.6) && this.flakes.length < 900; k++) loose({ t: T0, x: x + (Math.random() - 0.5) * cw, y: y0 + (up ? -1 : 1) * Math.random() * take, r: rnd(0.9, 2.3), vx: dir * rnd(0.4, 1.4) + rnd(-0.6, 0.6), vy: (up ? 1 : -1) * Math.random() * 1.4, a: 0.85, col: T0.cols[0], rot: 0, vr: 0 });
        }
      } else for (let i = l.it.length - 1; i >= 0; i--) {
        const it = l.it[i];
        if (near ? Math.abs(l.x + it.x - near.x) > 16 : Math.random() > part) continue;
        l.it.splice(i, 1); loose({ t: it.t, x: l.x + it.x, y: l.y - 2, r: it.r, vx: dir * rnd(0.4, 1.4) + rnd(-0.8, 0.8), vy: -rnd(0.8, 2.6), col: it.col });
      }
      if (th.bloom) for (const f of this.blooms(l)) {
        if (near) { const [x, y] = this.bloomPos(l, f, t); if (Math.abs(x - near.x) < 6 && Math.abs(y - near.y) < 12) this.shed(l, f, dir); }
        else if (Math.random() < part * 0.42) this.later(rnd(0, 620), () => this.shed(l, f, dir));
      }
    }
    if (th.crowns === 'lucia') for (const cd of this.allCandles()) {
      if (near) { if (Math.abs(cd.x - near.x) < 4.5 && near.y > cd.y - cd.h - 12 && near.y < cd.y + 4) this.snuff(cd, dir); }
      else if (Math.random() < part * 0.4) this.later(rnd(0, 620), () => this.snuff(cd, dir));
    }
    if (th.lights) this.bulbs.forEach((b, bi) => {
      if (!b) return;
      if (near) { if (Math.hypot(b[0] - near.x, b[1] - near.y) < 9) this.out.set('b' + bi, rnd(900, 2200)); }
      else if (Math.random() < part * 0.3) this.later(rnd(0, 600), () => this.out.set('b' + bi, rnd(300, 1400)));
    });
    for (const s of this.sitters) {
      if (!s.on) continue; const p = this.sitPos(s); if (!p) continue;
      if (near) { if (Math.abs(p.x - near.x) < 13 && near.y > p.y - 24 && near.y < p.y + 8) this.drop(s, dir); continue; }
      s.wob = 1;
      if (!s.pending && Math.random() < part * 0.45) { s.pending = true; this.later(rnd(60, 620), () => this.drop(s, dir)); }
    }
    if (th.balloons) for (let i = this.balloons.length - 1; i >= 0; i--) {
      const b = this.balloons[i];
      if (near) { if (Math.hypot(b.x - near.x, b.y - near.y) < b.r + 5) this.pop(i); }
      else { b.vx += dir * rnd(0.6, 1.6); b.vy += rnd(2, 5) * part; if (Math.random() < part * 0.2) this.later(rnd(0, 500), () => { const j = this.balloons.indexOf(b); if (j >= 0) this.pop(j); }); }
    }
    if (th.webs && near) { const sp = this.spiderPos(t); if (Math.hypot(sp.x - near.x, sp.y - near.y) < 16) this.spider.hide = 2600; }
    if (!near) {
      if (th.webs) { this.web = Math.max(0, this.web - part * 1.3); this.spider.hide = 1800; }
      this.swingV += dir * 0.05 * part;
      if (th.fire) { this.flare = Math.min(1.6, this.flare + part); const fp = this.firePos(); for (let k = 0; k < 30; k++) this.fx.push({ x: fp.x + rnd(-14, 14), y: fp.y - rnd(6, 26), vx: dir * rnd(0.2, 1) + rnd(-1.4, 1.4), vy: -rnd(2, 6), g: 0.02, drag: 0.975, life: rnd(600, 1500), max: 1500, col: pick(['#FFB35A', '#FF8A3D', '#FFD16A']), r: rnd(0.9, 1.9), trail: true }); }
    }
  }
  place() { if (this.win) this.win.style.transform = 'translate(' + this.off.x + 'px,' + this.off.y + 'px)'; }
  scale() { return this.win ? this.win.getBoundingClientRect().width / this.win.offsetWidth || 1 : 1; }
  jiggle() {
    if (!this.win || !this.win.animate) return;
    const b = 'translate(' + this.off.x + 'px,' + this.off.y + 'px) ';
    this.win.animate([0, 16, -14, 11, -8, 5, -2, 0].map((x) => ({ transform: b + 'translateX(' + x + 'px)' })), { duration: 520, easing: 'ease-out' });
  }
  brush(e) {
    if (!this.win || this.dragging || !this.state.on) return;
    const r = this.win.getBoundingClientRect(), k = this.scale(), near = { x: (e.clientX - r.left) / k, y: (e.clientY - r.top) / k }, dir = (e.movementX || 0) > 0 ? 1.2 : -1.2;
    this.knock(0.8, dir, near);
    for (let i = this.flakes.length - 1; i >= 0; i--) { const f = this.flakes[i]; if (f.t.shape === 'heart' && !f.loose && Math.hypot(f.x - near.x, f.y - near.y) < f.r + 7) { this.flakes.splice(i, 1); for (let j = 0; j < 7; j++) { const a = (j / 7) * TAU; this.fx.push({ x: f.x, y: f.y, vx: Math.cos(a) * 1.6, vy: Math.sin(a) * 1.6, drag: 0.94, life: 520, max: 520, col: f.col[0], r: 1.5, glow: 1 }); } } }
  }
  dragStart(e) {
    if (!this.els()) return;
    e.preventDefault();
    const k = this.scale(), view = this.doc.defaultView || window;
    let px = e.clientX, py = e.clientY, lt = performance.now(), dirWas = 0;
    this.dragging = true;
    const move = (ev) => {
      const dx = (ev.clientX - px) / k, dy = (ev.clientY - py) / k, t = performance.now(), v = dx / Math.max(1, t - lt);
      px = ev.clientX; py = ev.clientY; lt = t;
      const nx = Math.max(-70, Math.min(70, this.off.x + dx)), ny = Math.max(-28, Math.min(40, this.off.y + dy)), mx = nx - this.off.x, my = ny - this.off.y;
      this.off = { x: nx, y: ny }; this.place();
      for (const f of this.flakes) if (!f.loose) { f.x -= mx; f.y -= my; }
      for (const b of this.balloons) b.vx -= mx * 0.12;
      this.swingV -= mx * 0.004;
      const dir = Math.abs(v) > 0.35 ? Math.sign(v) : 0;
      if (dir && dirWas && dir !== dirWas) this.knock(Math.min(0.75, 0.3 + Math.abs(v) * 0.25), -dir * (2 + Math.abs(v) * 2));
      if (dir) dirWas = dir;
    };
    const up = () => { view.removeEventListener('pointermove', move); view.removeEventListener('pointerup', up); view.removeEventListener('pointercancel', up); this.dragging = false; this.unDrag = null; };
    this.unDrag = up;
    view.addEventListener('pointermove', move); view.addEventListener('pointerup', up); view.addEventListener('pointercancel', up);
  }

  renderVals() {
    const s = this.state, key = this.key(), th = THEMES[key];
    const v = {
      true: true, snowOn: s.on ? 'true' : 'false', snowCol: s.on ? '#5AA8E6' : '#8C939E', snowBg: s.on ? 'rgba(90,168,230,.12)' : 'transparent', toast: s.toast && s.on, toastText: th.toast,
      boot: (e) => { const el = e && e.currentTarget; if (el && el.classList && el.classList.contains('snowroot')) { this.root = el; this.doc = el.ownerDocument; } },
      toggleSnow: () => { const on = !this.state.on; if (!on) this.reset(); this.setState({ on, toast: false }); },
      hideToast: () => this.setState({ toast: false }),
      shakeBtn: () => { this.jiggle(); [0, 110, 230, 350].forEach((ms, i) => setTimeout(() => this.knock(0.6, i % 2 ? -3.2 : 3.2), ms)); },
      ffBtn: () => this.ff(1500),
    };
    for (const k of ORDER) {
      const on = k === key;
      v['th_' + k] = () => this.setState({ theme: k, toast: true, on: true });
      v['thp_' + k] = on ? 'true' : 'false'; v['thc_' + k] = on ? '#03121E' : '#B9BFC8'; v['thb_' + k] = on ? '#5AA8E6' : '#0F1216'; v['thw_' + k] = on ? 600 : 400;
    }
    return v;
  }
}
