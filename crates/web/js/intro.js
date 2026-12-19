// Opening animation. Runs at first paint, before the app's wasm has loaded:
// the wordmark shows and holds, then a helmet taller than the screen rides
// across and the app (map or sign-in) appears right behind it. The visor is
// glass, so the wordmark shows through it blurred.
//
// Everything that moves is an HTML layer moved by transform only, so the GPU
// runs the ride on its own while the app is still busy starting up. Drawing
// is done once: the cover and the lens image stay put while a window slides
// over them (a parent moving right, its child moving left by the same amount).
(() => {
  const W = innerWidth, H = innerHeight;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const PINK = '#ff2660', D = '#14181c';
  const SHELL = 'M86 340 C82 300 80 272 74 250 L30 232 C64 186 146 148 244 148 C316 148 356 198 356 260 V304 C356 326 342 340 320 340 Z';
  const VISOR = 'M232 214 H340 C350 214 356 222 356 232 V268 H244 C232 268 224 260 224 248 V222 C224 218 228 214 232 214 Z';
  const HOLD = 2000;                      // the wordmark stands still this long
  const K = H * 1.14 / 192;               // helmet 192 units tall, a bit taller than the screen
  const X0 = -K * (356 - 193) - 10;       // front just off the left edge
  const X1 = W + K * (193 - 30) + 20;     // spoiler tip, the rearmost point, past the right edge
  // Where the reveal edge sits on the helmet. Every point of the back that is
  // on screen lies left of it, so the cover ends under the shell.
  const EDGE = K * (152 - 193);
  // The helmet's box in its own units, and on screen before moving.
  const UX = 20, UY = 140, UW = 346, UH = 210;
  const bx = K * (UX - 193), by = H / 2 + K * (UY - 244), bw = K * UW, bh = K * UH;
  const vb = `viewBox="${UX} ${UY} ${UW} ${UH}" preserveAspectRatio="none"`;
  const fs = Math.round(Math.min(64, Math.max(40, W * 0.128)));
  const text = `<text x="${W / 2}" y="${H / 2 + fs * 0.34}" text-anchor="middle" fill="#fff"
    style="font:italic 700 ${fs}px 'Chakra Petch',sans-serif;letter-spacing:-.01em">Moto<tspan fill="${PINK}">Track</tspan></text>`;
  const screen = (inner, extra = '') => `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" style="position:absolute;inset:0;overflow:visible${extra}">${inner}</svg>`;
  // Glass: the visor, cut to the shell's curve.
  const glass = `<svg xmlns="http://www.w3.org/2000/svg" ${vb}><clipPath id="s"><path d="${SHELL}"/></clipPath><path d="${VISOR}" clip-path="url(#s)"/></svg>`;
  const layer = 'position:absolute;left:0;top:0;will-change:transform';
  const box = `position:absolute;left:${bx}px;top:${by}px;width:${bw}px;height:${bh}px;will-change:transform`;
  // Light from above on the glass, from the visor's top to its bottom.
  const vt = K * (214 - UY), vh = K * (268 - 214);
  const sheen = `linear-gradient(rgb(255 255 255/.16) ${vt}px, rgb(255 255 255/.03) ${vt + vh * 0.45}px, rgb(0 0 0/.25) ${vt + vh}px)`;

  const el = document.createElement('div');
  el.id = 'intro';
  el.setAttribute('aria-hidden', 'true');
  el.style.cssText = 'position:fixed;inset:0;z-index:100;pointer-events:none;overflow:hidden;contain:strict';
  el.innerHTML = `
<div class="cut" style="${layer};width:${W + K * 260 + 40}px;height:${H}px;overflow:hidden">
  <div class="still" style="${layer};width:${W}px;height:${H}px;background:${D}">
    <div class="word" style="position:absolute;inset:0;opacity:0;will-change:transform,opacity">${screen(text)}</div>
  </div>
</div>
<div class="mv" style="${box}">
  <svg xmlns="http://www.w3.org/2000/svg" width="100%" height="100%" ${vb} style="display:block">
    <path d="${SHELL}" fill="${PINK}"/><g stroke="${D}" stroke-width="10" stroke-linecap="round"><path d="M286 308 H318"/><path d="M282 324 H314"/></g>
  </svg>
</div>
<div class="mv" style="${box};-webkit-mask:url('data:image/svg+xml,${encodeURIComponent(glass)}') 0 0/100% 100%;mask:url('data:image/svg+xml,${encodeURIComponent(glass)}') 0 0/100% 100%">
  <div class="back" style="position:absolute;left:${-bx}px;top:${-by}px;width:${W}px;height:${H}px;will-change:transform">
    ${screen(`<filter id="i-lens" filterUnits="userSpaceOnUse" x="-60" y="-60" width="${W + 120}" height="${H + 120}" color-interpolation-filters="sRGB">
<feTurbulence type="fractalNoise" baseFrequency="0.006 0.03" numOctaves="2" seed="7" result="n"/>
<feGaussianBlur in="SourceGraphic" stdDeviation="2.6" result="b"/>
<feDisplacementMap in="b" in2="n" scale="22" xChannelSelector="R" yChannelSelector="G"/></filter>
<g filter="url(#i-lens)"><rect x="-60" y="-60" width="${W + 120}" height="${H + 120}" fill="${D}"/>${text}</g>`)}
  </div>
  <div style="position:absolute;inset:0;background:rgb(10 12 15/.38)"></div>
  <div style="position:absolute;inset:0;background:${sheen}"></div>
</div>`;
  document.body.appendChild(el);
  const $ = (s) => [...el.querySelectorAll(s)];
  const at = (x) => `translateX(${x}px)`;
  // Starting positions, so nothing jumps when the ride begins.
  $('.mv').forEach((g) => { g.style.transform = at(X0); });
  $('.back').forEach((g) => { g.style.transform = at(-X0); });
  $('.cut').forEach((g) => { g.style.transform = at(X0 + EDGE); });
  $('.still').forEach((g) => { g.style.transform = at(-(X0 + EDGE)); });

  const start = performance.now();
  let shown = 0;
  const FADE = reduce ? 1 : 260;
  const show = () => {
    if (shown) return;
    shown = performance.now();
    $('.word').forEach((w) => w.animate([{ opacity: 0, transform: 'scale(.94)' }, { opacity: 1, transform: 'none' }],
      { duration: FADE, easing: 'cubic-bezier(.2,.8,.3,1)', fill: 'forwards' }));
  };
  // Wait briefly for the wordmark font, never long.
  document.fonts.load(`italic 700 ${fs}px "Chakra Petch"`).then(show, show);
  setTimeout(show, 500);

  const app = () => document.querySelector('.shell, main.auth');
  const go = () => {
    if (reduce) {
      el.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 200, fill: 'forwards' }).finished.then(() => el.remove());
      return;
    }
    const ride = { duration: 900, easing: 'cubic-bezier(.55,0,.35,1)', fill: 'forwards' };
    // One shared start time keeps each window and its counter-move in step.
    const t0 = document.timeline.currentTime;
    const move = (sel, a, b) => $(sel).map((g) => {
      const x = g.animate([{ transform: at(a) }, { transform: at(b) }], ride);
      x.startTime = t0;
      return x;
    });
    const sweeps = move('.mv', X0, X1);
    move('.back', -X0, -X1);
    move('.cut', X0 + EDGE, X1 + EDGE);
    move('.still', -(X0 + EDGE), -(X1 + EDGE));
    const a = app();
    if (a) a.animate([{ transform: 'scale(1.05)' }, { transform: 'none' }], { duration: 520, delay: 680, easing: 'ease-out' });
    sweeps[0].finished.then(() => el.remove());
  };
  // Ride once the app has drawn and the wordmark has stood still for HOLD,
  // or give up waiting for the app after 6 s.
  const tick = () => {
    const now = performance.now();
    if ((shown && app() && now - shown > FADE + HOLD) || now - start > 6000) go();
    else setTimeout(tick, 60);
  };
  tick();
})();
