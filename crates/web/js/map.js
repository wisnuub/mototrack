// Thin wrapper around MapLibre. The Rust UI owns all state and calls in here.
(() => {
  const STYLES = {
    light: 'https://tiles.openfreemap.org/styles/liberty',
    dark: 'https://tiles.openfreemap.org/styles/dark',
  };
  const INDONESIA = { center: [113.9, -3.2], zoom: 4 };
  let map, theme, follow = null, firstFix = true;
  let destMarker, trackData = null, onPick = () => {}, onFollow = () => {};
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

  function drawTrack() {
    if (!map || !map.isStyleLoaded()) return;
    const data = { type: 'Feature', geometry: { type: 'LineString', coordinates: trackData || [] }, properties: {} };
    const src = map.getSource('track');
    if (src) return void src.setData(data);
    map.addSource('track', { type: 'geojson', data });
    const layout = { 'line-cap': 'round', 'line-join': 'round' };
    map.addLayer({ id: 'track-edge', type: 'line', source: 'track', layout, paint: { 'line-color': '#15191c', 'line-width': 9 } });
    map.addLayer({ id: 'track', type: 'line', source: 'track', layout, paint: { 'line-color': '#ff6b35', 'line-width': 5 } });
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

  const padding = () => {
    const wide = innerWidth >= 900;
    return wide ? { left: 70, top: 70, right: 70, bottom: 70 } : { left: 30, right: 30, top: 110, bottom: Math.round(innerHeight * 0.45) };
  };

  window.MotoMap = {
    init(id, dark, pick, followChanged) {
      onPick = pick;
      onFollow = followChanged;
      theme = dark ? 'dark' : 'light';
      let start = INDONESIA;
      try { start = JSON.parse(localStorage.getItem('moto.view')) || start; } catch {}
      map = new maplibregl.Map({
        container: id, style: STYLES[theme], ...start, attributionControl: { compact: true },
        pitchWithRotate: false, maxPitch: 0, fadeDuration: 150,
      });
      map.touchZoomRotate.disableRotation();
      map.on('styledata', drawTrack);
      map.on('style.load', brightenNight);
      // The style asks for a few icons its own sprite lacks.
      map.on('styleimagemissing', ({ id }) => map.hasImage(id) || map.addImage(id, { width: 1, height: 1, data: new Uint8Array(4) }));
      map.on('load', drawTrack);
      // Start with the credits folded into their (i) button.
      map.once('load', () => map.getContainer().querySelector('.maplibregl-ctrl-attrib')?.classList.remove('maplibregl-compact-show'));
      map.on('moveend', () => {
        const c = map.getCenter();
        localStorage.setItem('moto.view', JSON.stringify({ center: [c.lng, c.lat], zoom: map.getZoom() }));
      });
      const stop = () => { if (follow) { follow = null; onFollow(''); } };
      map.on('dragstart', stop);
      let timer;
      const cancel = () => clearTimeout(timer);
      map.on('touchstart', (e) => {
        cancel();
        if (e.points.length === 1) timer = setTimeout(() => onPick(e.lngLat.lat, e.lngLat.lng), 600);
      });
      for (const ev of ['touchend', 'touchmove', 'touchcancel', 'movestart']) map.on(ev, cancel);
      map.on('contextmenu', (e) => onPick(e.lngLat.lat, e.lngLat.lng));
      new ResizeObserver(() => map.resize()).observe(document.getElementById(id));
    },

    theme(dark) {
      const t = dark ? 'dark' : 'light';
      if (map && t !== theme) map.setStyle(STYLES[(theme = t)]);
    },

    // [{id,name,initials,logo,lat,lng,heading,speed,me,stale,sos,riding}]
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
        const face = p.logo || p.initials;
        if (r.faceKey !== face) {
          r.faceKey = face;
          r.face.textContent = p.logo ? '' : p.initials;
          r.face.style.backgroundImage = p.logo ? `url("${p.logo}")` : '';
        }
        r.root.classList.toggle('is-me', p.me);
        r.root.classList.toggle('is-stale', p.stale);
        r.root.classList.toggle('is-sos', p.sos);
        r.arrow.style.display = p.heading == null || p.speed < 5 ? 'none' : '';
        r.arrow.style.transform = `rotate(${p.heading || 0}deg)`;
        r.tag.textContent = p.speed >= 5 && !p.stale ? `${p.name} ${Math.round(p.speed)}` : p.name;
        r.root.style.zIndex = p.sos ? 3 : p.me ? 2 : 1;
        if (follow === p.id) map.easeTo({ center: [p.lng, p.lat], padding: padding(), duration: 900, easing: (x) => x });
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
      map.easeTo({ center: r.marker.getLngLat(), zoom: Math.max(map.getZoom(), 15), padding: padding(), duration: 700 });
      return true;
    },

    // Everyone, the destination and the open track on one screen.
    fit() {
      if (!map) return;
      const b = new maplibregl.LngLatBounds();
      if (trackData) trackData.forEach((c) => b.extend(c));
      else {
        riders.forEach((r) => b.extend(r.marker.getLngLat()));
        if (destMarker) b.extend(destMarker.getLngLat());
      }
      if (follow) { follow = null; onFollow(''); }
      if (!b.isEmpty()) map.fitBounds(b, { padding: padding(), maxZoom: 15, duration: 800 });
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
      drawTrack();
      if (trackData && trackData.length) MotoMap.fit();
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
