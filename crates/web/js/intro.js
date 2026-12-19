// Opening animation. Runs at first paint, before the app's wasm has loaded:
// the wordmark shows at once, then a helmet taller than the screen rides
// across and the app (map or sign-in) appears right behind it. The visor is
// glass, so the wordmark shows through it blurred.
(() => {
  const W = innerWidth, H = innerHeight;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const PINK = '#ff2660', D = '#14181c';
  const SHELL = 'M86 340 C82 300 80 272 74 250 L30 232 C64 186 146 148 244 148 C316 148 356 198 356 260 V304 C356 326 342 340 320 340 Z';
  const VISOR = 'M232 214 H340 C350 214 356 222 356 232 V268 H244 C232 268 224 260 224 248 V222 C224 218 228 214 232 214 Z';
  // Everything left of the helmet's back: already revealed.
  const BEHIND = 'M244 -9000 V148 C146 148 64 186 30 232 L74 250 C80 272 82 300 86 340 V9000 H-9000 V-9000 Z';
  const K = H * 1.14 / 192;               // helmet 192 units tall, a bit taller than the screen
  const X0 = -K * (356 - 193) - 10;       // front just off the left edge
  const X1 = W + K * (193 - 30) + 20;     // spoiler tip, the rearmost point, past the right edge
  const place = `translate(0 ${H / 2}) scale(${K}) translate(-193 -244)`;
  const fs = Math.round(Math.min(64, Math.max(40, W * 0.128)));
  const word = `<text class="w" x="${W / 2}" y="${H / 2 + fs * 0.34}" text-anchor="middle">Moto<tspan fill="${PINK}">Track</tspan></text>`;
  const big = 'x="-9000" y="-9000" width="18000" height="18000"';
  const mv = (inner) => `<g class="mv"><g transform="${place}">${inner}</g></g>`;

  const el = document.createElement('div');
  el.id = 'intro';
  el.setAttribute('aria-hidden', 'true');
  el.style.cssText = `position:fixed;inset:0;z-index:100;background:transparent;pointer-events:none`;
  el.innerHTML = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" style="display:block">
<style>.w{font:italic 700 ${fs}px 'Chakra Petch',sans-serif;fill:#fff;opacity:0;letter-spacing:-.01em}</style>
<defs>
<mask id="i-gone" maskUnits="userSpaceOnUse" ${big}><rect ${big} fill="#fff"/>${mv(`<path d="${BEHIND}" fill="#000"/>`)}</mask>
<mask id="i-glass" maskUnits="userSpaceOnUse" ${big}>${mv(`<path d="${VISOR}" fill="#fff"/><path d="M-9000 -9000 H9000 V9000 H-9000 Z ${SHELL}" fill="#000" fill-rule="evenodd"/>`)}</mask>
<filter id="i-lens" filterUnits="userSpaceOnUse" x="-60" y="-60" width="${W + 120}" height="${H + 120}" color-interpolation-filters="sRGB">
<feTurbulence type="fractalNoise" baseFrequency="0.006 0.03" numOctaves="2" seed="7" result="n"/>
<feGaussianBlur in="SourceGraphic" stdDeviation="2.6" result="b"/>
<feDisplacementMap in="b" in2="n" scale="22" xChannelSelector="R" yChannelSelector="G"/></filter>
<linearGradient id="i-sheen" gradientUnits="userSpaceOnUse" x1="0" y1="${H / 2 - K * 30}" x2="0" y2="${H / 2 + K * 24}">
<stop offset="0" stop-color="#fff" stop-opacity=".16"/><stop offset=".45" stop-color="#fff" stop-opacity=".03"/>
<stop offset="1" stop-color="#000" stop-opacity=".25"/></linearGradient>
</defs>
<g mask="url(#i-gone)"><rect width="${W}" height="${H}" fill="${D}"/>${word}</g>
${mv(`<path d="${SHELL}" fill="${PINK}"/><g stroke="${D}" stroke-width="10" stroke-linecap="round"><path d="M286 308 H318"/><path d="M282 324 H314"/></g>`)}
<g mask="url(#i-glass)"><g filter="url(#i-lens)"><rect x="-60" y="-60" width="${W + 120}" height="${H + 120}" fill="${D}"/>${word}</g>
<rect width="${W}" height="${H}" fill="#0a0c0f" fill-opacity=".38"/><rect width="${W}" height="${H}" fill="url(#i-sheen)"/></g>
</svg>`;
  document.body.appendChild(el);
  const movers = [...el.querySelectorAll('.mv')];
  movers.forEach((g) => { g.style.transform = `translateX(${X0}px)`; });

  const start = performance.now();
  let shown = 0;
  const show = () => {
    if (shown) return;
    shown = performance.now();
    el.querySelectorAll('.w').forEach((t) => {
      t.style.transformBox = 'fill-box';
      t.style.transformOrigin = 'center';
      t.animate([{ opacity: 0, transform: 'scale(.94)' }, { opacity: 1, transform: 'none' }],
        { duration: reduce ? 1 : 260, easing: 'cubic-bezier(.2,.8,.3,1)', fill: 'forwards' });
    });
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
    const ride = { duration: 820, easing: 'cubic-bezier(.55,0,.35,1)', fill: 'forwards' };
    const sweeps = movers.map((g) => g.animate([{ transform: `translateX(${X0}px)` }, { transform: `translateX(${X1}px)` }], ride));
    const a = app();
    if (a) a.animate([{ transform: 'scale(1.05)' }, { transform: 'none' }], { duration: 500, delay: 620, easing: 'ease-out' });
    sweeps[0].finished.then(() => el.remove());
  };
  // Ride once the app has drawn and the wordmark had a moment, or give up waiting after 4 s.
  const tick = () => {
    const now = performance.now();
    if ((shown && app() && now - shown > 450) || now - start > 4000) go();
    else setTimeout(tick, 60);
  };
  tick();
})();
