// Thin wrapper around MapLibre. The Rust UI owns all state and calls in here.
(() => {
  const STYLES = {
    light: 'https://tiles.openfreemap.org/styles/liberty',
    dark: 'https://tiles.openfreemap.org/styles/dark',
  };
  const INDONESIA = { center: [109.6, -7.6], zoom: 5.2 };
  let map, theme, follow = null, firstFix = true;
  let destMarker, trackData = null, routeData = null, heatData = null, stopMarkers = [], driving = false, lock = null, aim = null;
  let onPick = () => {}, onFollow = () => {}, onMove = () => {};
  const riders = new Map();

  const el = (tag, cls, text) => {
    const n = document.createElement(tag);
    n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  };

  // The stock dark style hides its roads; at night they matter most.
  const NIGHT = {
    highway_path: '#2b3237', highway_minor: '#3a444b', highway_major_subtle: '#4b5860',
    highway_major_casing: '#20282d', highway_major_inner: '#5d6c75', highway_motorway_subtle: '#6b5a3c',
    highway_motorway_casing: '#20282d', highway_motorway_inner: '#8a7247', water: '#16303d', waterway: '#1d3d4d',
  };
  function brightenNight() {
    if (theme !== 'dark') return;
    for (const l of map.getStyle()?.layers || []) {
      if (NIGHT[l.id]) map.setPaintProperty(l.id, l.type === 'fill' ? 'fill-color' : 'line-color', NIGHT[l.id]);
      else if (/^(highway_name|place)_/.test(l.id)) map.setPaintProperty(l.id, 'text-color', '#a9b6bd');
    }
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
    put('heat', { type: 'FeatureCollection', features: (heatData || []).map((c) => ({ type: 'Feature', geometry: { type: 'Point', coordinates: [c.lng, c.lat] }, properties: { n: c.riders } })) }, () =>
      map.addLayer({ id: 'heat', type: 'heatmap', source: 'heat', paint: {
        'heatmap-weight': ['min', 1, ['/', ['get', 'n'], 12]],
        'heatmap-radius': ['interpolate', ['exponential', 2], ['zoom'], 8, 3, 13, 18, 17, 90],
        'heatmap-opacity': .7,
        'heatmap-color': ['interpolate', ['linear'], ['heatmap-density'], 0, 'rgba(255,107,53,0)', .2, '#f2b64a', .6, '#ff6b35', 1, '#c81e2c'],
      } }, names));
    put('route', path(routeData?.line, { faint: !!routeData?.faint }), () => {
      const faint = (a, b) => ['case', ['get', 'faint'], a, b];
      map.addLayer({ id: 'route-edge', type: 'line', source: 'route', layout: round, paint: { 'line-color': '#fff', 'line-width': 10, 'line-opacity': faint(.6, 1) } }, names);
      map.addLayer({ id: 'route', type: 'line', source: 'route', layout: round, paint: { 'line-color': '#1a66d6', 'line-width': 6, 'line-opacity': faint(.55, 1) } }, names);
    });
    put('track', path(trackData), () => {
      map.addLayer({ id: 'track-edge', type: 'line', source: 'track', layout: round, paint: { 'line-color': '#15191c', 'line-width': 9 } }, names);
      map.addLayer({ id: 'track', type: 'line', source: 'track', layout: round, paint: { 'line-color': '#ff6b35', 'line-width': 5 } }, names);
    });
  }

  function riderNode() {
    const root = el('div', 'rider');
    const arrow = el('div', 'rider-arrow');
    const face = el('div', 'rider-face');
    const tag = el('div', 'rider-tag');
    root.append(arrow, face, tag);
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

  window.MotoMap = {
    init(id, dark, picked, followChanged, moved) {
      onMove = moved;
      onPick = picked;
      onFollow = followChanged;
      theme = dark ? 'dark' : 'light';
      let start = INDONESIA;
      try { start = JSON.parse(localStorage.getItem('moto.view')) || start; } catch {}
      map = new maplibregl.Map({
        container: id, style: STYLES[theme], ...start, attributionControl: { compact: true },
        pitchWithRotate: false, maxPitch: 55, fadeDuration: 150,
      });
      map.touchZoomRotate.disableRotation();
      map.touchPitch.disable();
      map.on('styledata', draw);
      map.on('style.load', brightenNight);
      // The style asks for a few icons its own sprite lacks.
      map.on('styleimagemissing', ({ id }) => map.hasImage(id) || map.addImage(id, { width: 1, height: 1, data: new Uint8Array(4) }));
      map.on('load', draw);
      // Start with the credits folded into their (i) button.
      map.once('load', () => map.getContainer().querySelector('.maplibregl-ctrl-attrib')?.classList.remove('maplibregl-compact-show'));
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
      if (map && t !== theme) map.setStyle(STYLES[(theme = t)]);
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
        r.arrow.style.transform = `rotate(${r.heading - map.getBearing()}deg)`;
        r.tag.textContent = p.speed >= 5 && !p.stale ? `${p.name} ${Math.round(p.speed)}` : p.name;
        r.root.style.zIndex = p.sos ? 3 : p.me ? 2 : 1;
        if (follow === p.id) {
          const view = { center: [p.lng, p.lat], duration: 900, easing: (x) => x };
          // Each fix interrupts the zoom that following started.
          if (aim != null && Math.abs(map.getZoom() - aim) < 0.05) aim = null;
          if (aim != null) view.zoom = aim;
          if (driving && p.me) {
            if (p.speed >= 5 && p.heading != null) view.bearing = p.heading;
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
        ...(me ? { padding: ahead(), pitch: 50, bearing: r.heading || 0 } : { padding: padding() }),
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

    heat(json) {
      heatData = json ? JSON.parse(json) : null;
      draw();
    },

    // Direction of travel up, tilted, screen stays on.
    async drive(on) {
      driving = on;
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
