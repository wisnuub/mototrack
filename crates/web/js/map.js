// Thin wrapper around MapLibre. The Rust UI owns all state and calls in here.
(() => {
  const LIGHT = 'https://tiles.openfreemap.org/styles/liberty';
  const INDONESIA = { center: [109.6, -7.6], zoom: 5.2 };
  let map, theme, follow = null, firstFix = true;
  let destMarker, trackData = null, routeData = null, heatData = null, stopMarkers = [], driving = false, lock = null, aim = null;
  let onPick = () => {}, onFollow = () => {}, onMove = () => {}, onEvent = () => {}, onSpot = () => {};
  const riders = new Map(), events = new Map();
  // Compass: which way the phone points, for when GPS has no heading yet.
  let compass = null, compassAt = 0;
  let spotMarkers = [];

  const el = (tag, cls, text) => {
    const n = document.createElement(tag);
    n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  };

  // Night: the detailed day style repainted. The stock dark style hides most
  // roads, and at night they matter most.
  const NIGHT = [
    [/^background$/, 'background-color', '#181d22'],
    [/^park$|landcover_wood|landcover_grass/, 'fill-color', '#1c2922'],
    [/^park_outline$/, 'line-color', '#1f2d25'],
    [/landuse_residential/, 'fill-color', '#1d2328'],
    [/landcover_ice/, 'fill-color', '#262d33'],
    [/landcover_sand/, 'fill-color', '#27261f'],
    [/landcover_wetland/, 'fill-color', '#1a2626'],
    [/^landuse_/, 'fill-color', '#1f2627'],
    [/^water$/, 'fill-color', '#0c1f2b'],
    [/^waterway_/, 'line-color', '#173244'],
    [/^aeroway_fill$/, 'fill-color', '#22272c'],
    [/^aeroway_/, 'line-color', '#343a40'],
    [/casing/, 'line-color', '#101417'],
    [/rail/, 'line-color', '#40464c'],
    [/path_pedestrian/, 'line-color', '#2c3338'],
    [/motorway/, 'line-color', '#a27a43'],
    [/trunk_primary/, 'line-color', '#76818b'],
    [/secondary_tertiary|_link$/, 'line-color', '#5c666f'],
    [/minor|service_track|street/, 'line-color', '#3a434a'],
    [/^building$/, 'fill-color', '#252c32'],
    [/^building-3d$/, 'fill-extrusion-color', '#252c32'],
    [/^boundary/, 'line-color', '#59616a'],
  ];
  const LABELS = [
    [/^label_/, '#e3e8eb'],
    [/water/, '#6d98b5'],
    [/^highway-name/, '#b3bdc4'],
    [/./, '#99a4ac'],
  ];
  function night(style) {
    for (const l of style.layers) {
      const p = (l.paint ||= {});
      if (l.type === 'raster') Object.assign(p, { 'raster-brightness-max': 0.3, 'raster-saturation': -0.6 });
      if (l.type === 'symbol') {
        if (/shield/.test(l.id)) continue;
        p['text-color'] = LABELS.find(([re]) => re.test(l.id))[1];
        p['text-halo-color'] = '#101417';
        p['icon-opacity'] = 0.75;
        continue;
      }
      if (l.id === 'road_area_pattern') { p['fill-opacity'] = 0.1; continue; }
      const rule = NIGHT.find(([re]) => re.test(l.id));
      if (rule && rule[1].startsWith(l.type === 'fill-extrusion' ? 'fill-extrusion' : l.type)) p[rule[1]] = rule[2];
      if (l.type === 'fill') delete p['fill-outline-color'];
    }
    return style;
  }
  let nightStyle = null;
  async function styleFor(dark) {
    if (!dark) return LIGHT;
    nightStyle ||= fetch(LIGHT).then((r) => r.json()).then(night);
    return nightStyle;
  }

  // The credits stay folded into their (i) button. MapLibre opens them
  // again whenever a new style brings its own.
  function fold() {
    map.getContainer().querySelector('.maplibregl-ctrl-attrib')?.classList.remove('maplibregl-compact-show');
  }
  function restyle(s) {
    map.setStyle(s, { diff: false });
    map.once('idle', fold);
  }

  // Everything drawn by us. Runs again after every style change.
  function draw() {
    if (!map || !map.isStyleLoaded()) return;
    // Above every road, below the names.
    const layers = map.getStyle().layers.filter((l) => !['heat', 'route', 'track'].includes(l.source));
    const names = layers[layers.findLastIndex((l) => l.type !== 'symbol') + 1]?.id;
    const round = { 'line-cap': 'round', 'line-join': 'round' };
    const put = (id, data, add) => {
      const src = map.getSource(id);
      if (src) return void src.setData(data);
      map.addSource(id, { type: 'geojson', data });
      add();
    };
    const path = (c, p = {}) => ({ type: 'Feature', geometry: { type: 'LineString', coordinates: c || [] }, properties: p });
    const cells = (heatData || []).map((c) => ({ type: 'Feature', geometry: { type: 'Point', coordinates: [c.lng, c.lat] }, properties: { n: c.riders, f: c.speeders || 0 } }));
    put('heat', { type: 'FeatureCollection', features: cells }, () => {
      // Busy roads glow softly; where riders speed the map turns red.
      map.addLayer({ id: 'heat', type: 'heatmap', source: 'heat', filter: ['==', ['get', 'f'], 0], paint: {
        'heatmap-weight': ['min', 1, ['/', ['get', 'n'], 12]],
        'heatmap-radius': ['interpolate', ['exponential', 2], ['zoom'], 8, 3, 13, 18, 17, 90],
        'heatmap-opacity': .5,
        'heatmap-color': ['interpolate', ['linear'], ['heatmap-density'], 0, 'rgba(242,182,74,0)', .3, 'rgba(242,182,74,.6)', 1, '#f29a3a'],
      } }, names);
      map.addLayer({ id: 'fast', type: 'heatmap', source: 'heat', filter: ['>', ['get', 'f'], 0], paint: {
        'heatmap-weight': ['interpolate', ['linear'], ['get', 'f'], 1, .45, 5, 1],
        'heatmap-intensity': ['interpolate', ['linear'], ['zoom'], 8, 1, 15, 2],
        'heatmap-radius': ['interpolate', ['exponential', 2], ['zoom'], 8, 5, 13, 24, 17, 110],
        'heatmap-opacity': .85,
        'heatmap-color': ['interpolate', ['linear'], ['heatmap-density'], 0, 'rgba(230,40,60,0)', .2, 'rgba(255,90,40,.7)', .5, '#e8283c', 1, '#9b1030'],
      } }, names);
    });
    put('route', path(routeData?.line, { faint: !!routeData?.faint }), () => {
      const faint = (a, b) => ['case', ['get', 'faint'], a, b];
      map.addLayer({ id: 'route-edge', type: 'line', source: 'route', layout: round, paint: { 'line-color': '#fff', 'line-width': 10, 'line-opacity': faint(.6, 1) } }, names);
      map.addLayer({ id: 'route', type: 'line', source: 'route', layout: round, paint: { 'line-color': '#1a66d6', 'line-width': 6, 'line-opacity': faint(.55, 1) } }, names);
    });
    put('track', path(trackData), () => {
      map.addLayer({ id: 'track-edge', type: 'line', source: 'track', layout: round, paint: { 'line-color': '#15191c', 'line-width': 9 } }, names);
      map.addLayer({ id: 'track', type: 'line', source: 'track', layout: round, paint: { 'line-color': '#ff2660', 'line-width': 5 } }, names);
    });
  }

  function riderNode() {
    const root = el('div', 'rider');
    const arrow = el('div', 'rider-arrow');
    const face = el('div', 'rider-face');
    const tag = el('div', 'rider-tag');
    // Three hopping dots, shown while the phone says nothing.
    const wait = el('div', 'rider-wait');
    wait.append(el('b'), el('b'), el('b'));
    root.append(arrow, face, tag, wait);
    return { root, arrow, face, tag };
  }

  // Glide between fixes, so riders move instead of hopping once a second.
  function glide(r, lng, lat) {
    const from = r.marker.getLngLat();
    const far = Math.abs(from.lng - lng) + Math.abs(from.lat - lat) > 0.02;
    cancelAnimationFrame(r.raf);
    if (far || document.hidden || matchMedia('(prefers-reduced-motion: reduce)').matches) {
      r.marker.setLngLat([lng, lat]);
      return;
    }
    const t0 = performance.now();
    const step = (t) => {
      const k = Math.min(1, (t - t0) / 900);
      r.marker.setLngLat([from.lng + (lng - from.lng) * k, from.lat + (lat - from.lat) * k]);
      if (k < 1) r.raf = requestAnimationFrame(step);
    };
    r.raf = requestAnimationFrame(step);
  }

  // Keeps what matters clear of the sheet, wherever it was dragged.
  const padding = () => {
    if (innerWidth >= 900) return { left: 70, top: 70, right: 70, bottom: 70 };
    const sheet = document.querySelector('.sheet');
    const covered = sheet ? innerHeight - sheet.getBoundingClientRect().top : 0;
    return { left: 46, right: 84, top: 120, bottom: Math.min(Math.round(innerHeight * 0.64), covered + 50) };
  };
  // While navigating the rider sits low on the screen: the road ahead counts.
  const ahead = () => ({ left: 0, right: 0, top: Math.round(innerHeight * 0.42), bottom: 0 });

  // Standing or slow, GPS has no direction: turn the map with the phone.
  // Moving, the direction of travel wins (see riders()).
  function turned(e) {
    let h = e.webkitCompassHeading;
    if (h == null && e.alpha != null && (e.absolute || e.type === 'deviceorientationabsolute')) h = 360 - e.alpha;
    if (h == null || Number.isNaN(h)) return;
    h = (h + (screen.orientation?.angle || 0) + 360) % 360;
    // Smooth the jitter of the magnetometer.
    if (compass == null) compass = h;
    else compass = (compass + (((h - compass + 540) % 360) - 180) * 0.3 + 360) % 360;
    if (!map || !driving || !follow) return;
    const r = riders.get(follow);
    if (!r || r.moving || !r.root.classList.contains('is-me')) return;
    const now = performance.now();
    const off = Math.abs(((compass - map.getBearing() + 540) % 360) - 180);
    if (now - compassAt < 250 || off < 4) return;
    compassAt = now;
    map.easeTo({ center: r.marker.getLngLat(), bearing: compass, padding: ahead(), pitch: 50, duration: 250, easing: (x) => x });
  }

  window.MotoMap = {
    init(id, dark, picked, followChanged, moved, opened, spotted) {
      onMove = moved;
      onEvent = opened;
      onSpot = spotted;
      onPick = picked;
      onFollow = followChanged;
      theme = dark ? 'dark' : 'light';
      let start = INDONESIA;
      try { start = JSON.parse(localStorage.getItem('moto.view')) || start; } catch {}
      // The night style is built first; until then a plain dark ground.
      const blank = { version: 8, sources: {}, layers: [{ id: 'background', type: 'background', paint: { 'background-color': '#181d22' } }] };
      map = new maplibregl.Map({
        container: id, style: dark ? blank : LIGHT, ...start, attributionControl: { compact: true },
        pitchWithRotate: false, maxPitch: 55, fadeDuration: 150,
      });
      if (dark) styleFor(true).then((s) => theme === 'dark' && restyle(s)).catch(() => {});
      const far = () => map.getContainer().classList.toggle('far', map.getZoom() < 10);
      map.on('zoomend', far);
      far();
      map.touchZoomRotate.disableRotation();
      map.touchPitch.disable();
      map.on('styledata', draw);
      // The style asks for a few icons its own sprite lacks.
      map.on('styleimagemissing', ({ id }) => map.hasImage(id) || map.addImage(id, { width: 1, height: 1, data: new Uint8Array(4) }));
      map.on('load', draw);
      map.once('load', fold);
      map.on('moveend', () => {
        const c = map.getCenter();
        localStorage.setItem('moto.view', JSON.stringify({ center: [c.lng, c.lat], zoom: map.getZoom() }));
        onMove();
      });
      const stop = () => { if (follow) { follow = null; onFollow(''); } };
      map.on('dragstart', stop);
      map.on('zoomstart', (e) => { if (e.originalEvent) aim = null; });
      // Holding a finger still. Phones report it as a context menu, some
      // browsers not at all, so the timer covers those.
      let timer, last = 0;
      const pick = (at) => {
        clearTimeout(timer);
        if (Date.now() - last < 1000) return;
        last = Date.now();
        onPick(at.lat, at.lng);
      };
      const cancel = () => clearTimeout(timer);
      let from, down = 0;
      map.on('touchstart', (e) => {
        cancel();
        from = e.point;
        down = e.originalEvent.timeStamp;
        if (e.points.length === 1) timer = setTimeout(() => pick(map.unproject(e.point)), 600);
      });
      map.on('touchmove', (e) => { if (e.point.dist(from) > 8) cancel(); });
      map.on('touchcancel', cancel);
      map.on('touchend', (e) => {
        cancel();
        // Lifting the finger must not click on what just opened below it.
        if (Date.now() - last < 5000 && e.originalEvent.timeStamp - down > 500) e.originalEvent.preventDefault();
      });
      map.on('contextmenu', (e) => pick(e.lngLat));
      new ResizeObserver(() => map.resize()).observe(document.getElementById(id));
    },

    theme(dark) {
      const t = dark ? 'dark' : 'light';
      if (!map || t === theme) return;
      theme = t;
      styleFor(dark).then((s) => theme === t && restyle(s)).catch(() => {});
    },

    // [{id,kind,icon,title,when,live,official,poster,lat,lng}]: stickers that say how long is left.
    events(json) {
      if (!map) return;
      const seen = new Set();
      for (const e of JSON.parse(json)) {
        seen.add(e.id);
        let m = events.get(e.id);
        if (!m) {
          const n = el('button', 'event-pin');
          n.type = 'button';
          const badge = el('span', 'event-pin-icon');
          badge.innerHTML = `<svg class="icon" aria-hidden="true"><use href="/assets/icons.svg#${e.icon}"></use></svg>`;
          const text = el('span', 'event-pin-text');
          const title = el('b'), when = el('small');
          text.append(title, when);
          n.append(badge, text);
          n.addEventListener('click', (ev) => { ev.stopPropagation(); onEvent(e.id); });
          m = { n, title, when, marker: new maplibregl.Marker({ element: n, anchor: 'bottom' }).setLngLat([e.lng, e.lat]).addTo(map) };
          events.set(e.id, m);
        }
        m.n.className = `event-pin ${e.kind}${e.live ? ' live' : ''}${e.official ? ' brand' : ''}`;
        // A poster says more than the icon. Set only when it changes.
        const look = e.poster || e.icon;
        if (m.look !== look) {
          m.look = look;
          const badge = m.n.querySelector('.event-pin-icon');
          badge.classList.toggle('poster', !!e.poster);
          badge.innerHTML = e.poster
            ? `<img src="${e.poster}" alt="">`
            : `<svg class="icon" aria-hidden="true"><use href="/assets/icons.svg#${e.icon}"></use></svg>`;
        }
        m.n.setAttribute('aria-label', `${e.title}, ${e.when}`);
        m.title.textContent = e.title;
        m.when.textContent = e.when;
        m.marker.setLngLat([e.lng, e.lat]);
      }
      for (const [id, m] of events) {
        if (seen.has(id)) continue;
        m.marker.remove();
        events.delete(id);
      }
    },

    // [{id,name,initials,face,photo,lat,lng,heading,speed,me,stale,sos,riding}]
    riders(json) {
      if (!map) return;
      const list = JSON.parse(json);
      const seen = new Set();
      for (const p of list) {
        seen.add(p.id);
        let r = riders.get(p.id);
        if (!r) {
          r = riderNode();
          r.root.addEventListener('click', (e) => { e.stopPropagation(); MotoMap.follow(p.id); });
          r.marker = new maplibregl.Marker({ element: r.root, anchor: 'center' }).setLngLat([p.lng, p.lat]).addTo(map);
          riders.set(p.id, r);
        } else {
          glide(r, p.lng, p.lat);
        }
        const face = p.face || p.initials;
        if (r.faceKey !== face) {
          r.faceKey = face;
          r.face.textContent = p.face ? '' : p.initials;
          r.face.style.backgroundImage = p.face ? `url("${p.face}")` : '';
          r.face.classList.toggle('photo', p.photo);
        }
        r.root.classList.toggle('is-me', p.me);
        r.root.classList.toggle('is-stale', p.stale);
        r.root.classList.toggle('is-sos', p.sos);
        r.arrow.style.display = p.heading == null || p.speed < 5 ? 'none' : '';
        r.heading = p.heading || 0;
        r.moving = p.speed >= 5 && p.heading != null;
        r.arrow.style.transform = `rotate(${r.heading - map.getBearing()}deg)`;
        r.tag.textContent = p.speed >= 5 && !p.stale ? `${p.name} ${Math.round(p.speed)}` : p.name;
        r.root.style.zIndex = p.sos ? 3 : p.me ? 2 : 1;
        if (follow === p.id) {
          const view = { center: [p.lng, p.lat], duration: 900, easing: (x) => x };
          // Each fix interrupts the zoom that following started.
          if (aim != null && Math.abs(map.getZoom() - aim) < 0.05) aim = null;
          if (aim != null) view.zoom = aim;
          if (driving && p.me) {
            if (r.moving) view.bearing = p.heading;
            else if (compass != null) view.bearing = compass;
            map.easeTo({ ...view, padding: ahead(), pitch: 50 });
          } else map.easeTo({ ...view, padding: padding(), bearing: 0, pitch: 0 });
        }
      }
      for (const [id, r] of riders) {
        if (seen.has(id)) continue;
        cancelAnimationFrame(r.raf);
        r.marker.remove();
        riders.delete(id);
      }
      if (firstFix && list.length) {
        firstFix = false;
        MotoMap.fit();
      }
    },

    follow(id) {
      const r = riders.get(id);
      if (!map || !r) return false;
      follow = id;
      onFollow(id);
      const me = driving && r.root.classList.contains('is-me');
      aim = Math.max(map.getZoom(), me ? 16.5 : 15);
      map.easeTo({
        center: r.marker.getLngLat(), zoom: aim, duration: 700,
        ...(me ? { padding: ahead(), pitch: 50, bearing: r.moving ? r.heading : compass ?? r.heading ?? 0 } : { padding: padding() }),
      });
      return true;
    },

    // Everyone, the destination and the open track on one screen.
    fit() {
      if (!map) return;
      const b = new maplibregl.LngLatBounds();
      if (trackData) trackData.forEach((c) => b.extend(c));
      else if (routeData) {
        routeData.line.forEach((c) => b.extend(c));
        stopMarkers.forEach((m) => b.extend(m.getLngLat()));
        if (routeData.faint) riders.forEach((r) => b.extend(r.marker.getLngLat()));
      } else {
        riders.forEach((r) => b.extend(r.marker.getLngLat()));
        if (destMarker) b.extend(destMarker.getLngLat());
      }
      if (follow) { follow = null; onFollow(''); }
      // The map adds the padding it already has, so ask for the difference.
      const pad = padding(), has = map.getPadding();
      for (const k in pad) pad[k] -= has[k] || 0;
      if (!b.isEmpty()) map.fitBounds(b, { padding: pad, maxZoom: 15, duration: 800, bearing: 0, pitch: 0 });
    },

    destination(name, lat, lng) {
      if (destMarker) destMarker.remove();
      destMarker = null;
      if (!map || !name) return;
      const n = el('div', 'dest');
      n.append(el('span', 'dest-name', name));
      destMarker = new maplibregl.Marker({ element: n, anchor: 'bottom' }).setLngLat([lng, lat]).addTo(map);
    },

    track(json) {
      trackData = json ? JSON.parse(json) : null;
      draw();
      if (trackData && trackData.length) MotoMap.fit();
    },

    // {line:[[lng,lat]],faint} or ''
    route(json) {
      routeData = json ? JSON.parse(json) : null;
      draw();
    },

    // [{label,name,lat,lng}]
    stops(json) {
      stopMarkers.forEach((m) => m.remove());
      stopMarkers = map ? JSON.parse(json).map((s) => {
        const n = el('div', 'stop');
        n.append(el('b', '', s.label), el('span', '', s.name));
        return new maplibregl.Marker({ element: n, anchor: 'center' }).setLngLat([s.lng, s.lat]).addTo(map);
      }) : [];
    },

    // [{lat,lng,speeders}]: warning signs where riders speed.
    spots(json) {
      spotMarkers.forEach((m) => m.remove());
      spotMarkers = map ? JSON.parse(json || '[]').map((p) => {
        const n = el('button', 'spot-pin');
        n.type = 'button';
        n.setAttribute('aria-label', `Rawan ngebut, ${p.speeders} rider`);
        n.innerHTML = '<svg class="icon" aria-hidden="true"><use href="/assets/icons.svg#triangle-alert"></use></svg>';
        n.append(el('b', '', String(p.speeders)));
        n.addEventListener('click', (e) => { e.stopPropagation(); onSpot(p.lat, p.lng); });
        return new maplibregl.Marker({ element: n, anchor: 'center' }).setLngLat([p.lng, p.lat]).addTo(map);
      }) : [];
    },

    heat(json) {
      heatData = json ? JSON.parse(json) : null;
      draw();
    },

    // Direction of travel up, tilted, screen stays on.
    async drive(on) {
      driving = on;
      const kind = 'ondeviceorientationabsolute' in window ? 'deviceorientationabsolute' : 'deviceorientation';
      removeEventListener(kind, turned);
      compass = null;
      if (on) addEventListener(kind, turned);
      if (!on) {
        lock?.release().catch(() => {});
        lock = null;
        map?.easeTo({ bearing: 0, pitch: 0, padding: { top: 0, bottom: 0, left: 0, right: 0 }, duration: 500 });
        return;
      }
      lock = await navigator.wakeLock?.request('screen').catch(() => null);
    },

    speak(text) {
      if (!('speechSynthesis' in window)) return;
      const u = new SpeechSynthesisUtterance(text);
      u.lang = 'id-ID';
      speechSynthesis.cancel();
      if (text) speechSynthesis.speak(u);
    },

    // South, west, north, east.
    bounds() {
      const b = map?.getBounds();
      return JSON.stringify(b ? [b.getSouth(), b.getWest(), b.getNorth(), b.getEast()] : [0, 0, 0, 0]);
    },

    flyTo(lat, lng) {
      if (!map) return;
      if (follow) { follow = null; onFollow(''); }
      map.easeTo({ center: [lng, lat], zoom: Math.max(map.getZoom(), 15), padding: padding(), duration: 700 });
    },

    center() {
      if (!map) return '[0,0]';
      const c = map.getCenter();
      return JSON.stringify([c.lat, c.lng]);
    },

    // New group on screen: frame it once its riders arrive.
    reset() { firstFix = true; follow = null; },
  };
})();
