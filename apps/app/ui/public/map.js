// Thin MapLibre GL JS glue for the Leptos UI. MapLibre (~940 kB) is loaded only
// when the Restaurants tab first opens, so the scanner starts as fast as possible.
//
// The map always looks complete: the app loads every restaurant of an area much
// wider than the screen (`addArea`) and the map keeps what it has, so panning only
// adds pins, never empties the view. The filter is applied here, instantly. A typed
// search shows only its results (`setResults` + `useResults(true)`).
//
// It behaves like the usual map apps: a place appears with its name when there is room
// for both, the best-known first, and zooming in reveals the rest. Nothing is grouped
// into numbered circles. Places with gluten-free options are blue pins, seen from afar.
/* global maplibregl -- defined by vendor/maplibre-gl.js once it has loaded */
'use strict';
(function () {
  let loading = null;
  function load() {
    if (window.maplibregl) return Promise.resolve();
    if (loading) return loading;
    loading = new Promise(function (resolve, reject) {
      const css = document.createElement('link');
      css.rel = 'stylesheet';
      css.href = 'vendor/maplibre-gl.css';
      document.head.appendChild(css);
      const js = document.createElement('script');
      js.src = 'vendor/maplibre-gl.js';
      js.onload = function () {
        resolve();
      };
      js.onerror = function () {
        loading = null;
        reject(new Error('map'));
      };
      document.head.appendChild(js);
    });
    return loading;
  }

  // Same meaning as the list badges: favourable information is orientative (blue),
  // never a green "safe"; warnings stay red. The rest has the usual food orange.
  const COLORS = {
    DEDICATED_GLUTEN_FREE: '#1F4F8A',
    GLUTEN_FREE_OPTIONS: '#3F78BF',
    NO_GLUTEN_FREE_OPTIONS: '#B3261E',
    UNKNOWN: '#D9730D',
  };
  const FAVOURABLE = { DEDICATED_GLUTEN_FREE: true, GLUTEN_FREE_OPTIONS: true };
  // Pins kept in memory; beyond this the farthest from the view are dropped.
  const KEEP_MAX = 9000;
  const KEEP_AFTER_TRIM = 7000;
  // From this zoom on, the places without gluten-free information appear too.
  const REST_MIN_ZOOM = 11.5;
  // Free of the search field, the chips and the panel, in pixels.
  const CLEAR = { top: 160, bottom: 110, left: 40, right: 40 };
  // Places a filter frames when the view has none.
  const REVEAL_NEAREST = 3;
  // How far from a pin a finger still counts as on it, in pixels.
  const TAP_SLOP = 14;
  const STYLE_URL = 'https://tiles.openfreemap.org/styles/liberty';
  const dark = window.matchMedia('(prefers-color-scheme: dark)');

  let map = null;
  let ready = false;
  // No connection: the map files come from the area saved on the phone.
  let offline = false;
  let handlers = {};
  // A camera asked for before MapLibre finished loading (the location often arrives
  // first): used as the starting view instead of being lost.
  let camera = null;
  let selected = '';
  const area = new Map(); // id → {id,name,lat,lng,support,kind,rank}
  // Every place with gluten-free options, wherever it is: never dropped.
  const known = new Map();
  let me = null; // [lng, lat]
  let results = [];
  let showResults = false;
  let filter = 'all';
  let frame = 0;

  // ---------- base map ----------

  const LIGHT = {
    land: '#F6F6F4',
    park: '#CFEFD6',
    sand: '#F7F0DA',
    care: '#F9E9EA',
    water: '#94D8EC',
    building: '#EBEAE7',
    buildingLine: '#DFDDD9',
    motorway: '#A3B8CD',
    motorwayEdge: '#8DA5BD',
    main: '#CAD6E2',
    mainEdge: '#B7C6D5',
    street: '#FFFFFF',
    streetEdge: '#DDE2E7',
    path: '#E9ECEE',
    rail: '#CDD2D8',
    border: '#A9AFB6',
    place: '#3C4043',
    road: '#5C6670',
    waterText: '#2F7F9E',
    transit: '#3B6FB5',
    halo: '#FFFFFF',
    pinText: '#9A4B00',
    noText: '#8C1D18',
    goodText: '#16407A',
  };
  const DARK = {
    land: '#22282E',
    park: '#20382F',
    sand: '#35332B',
    care: '#33292D',
    water: '#0F2A3A',
    building: '#2A3138',
    buildingLine: '#343C44',
    motorway: '#5D7389',
    motorwayEdge: '#465869',
    main: '#465361',
    mainEdge: '#37424D',
    street: '#39424B',
    streetEdge: '#2A3138',
    path: '#313940',
    rail: '#414B55',
    border: '#6A747E',
    place: '#D5DADF',
    road: '#A3ADB7',
    waterText: '#6FB4CF',
    transit: '#8DB4EA',
    halo: '#1B2025',
    pinText: '#FFB877',
    noText: '#FFB4A8',
    goodText: '#A9CBFF',
  };
  const palette = function () {
    return dark.matches ? DARK : LIGHT;
  };

  function roadColor(id, c) {
    const edge = /casing/.test(id);
    if (/path/.test(id)) return edge ? c.streetEdge : c.path;
    if (/motorway/.test(id)) return edge ? c.motorwayEdge : c.motorway;
    if (/trunk|_link/.test(id)) return edge ? c.mainEdge : c.main;
    return edge ? c.streetEdge : c.street;
  }

  function fillColor(id, c) {
    if (/^water/.test(id)) return c.water;
    if (/sand/.test(id)) return c.sand;
    if (/hospital/.test(id)) return c.care;
    if (/ice|school|aeroway/.test(id)) return c.building;
    return c.park; // parks, woods, grass, pitches, cemeteries
  }

  function textColor(id, c) {
    if (/water/.test(id)) return c.waterText;
    if (/^highway/.test(id)) return c.road;
    if (/transit/.test(id)) return c.transit;
    return c.place;
  }

  // OpenFreeMap's style in the calm colours of today's map apps, with Spanish names
  // and without what costs time and says nothing here: relief, 3D buildings and the
  // map's own shops, which would repeat SafeEat's pins without their gluten data.
  const DROP =
    /^(natural_earth|building-3d|poi_r|landuse_residential|landcover_wetland|road_area|highway-shield-us|road_shield_us)/;
  function restyle(style) {
    const c = palette();
    const layers = style.layers
      .filter(function (l) {
        return !DROP.test(l.id);
      })
      .map(function (l) {
        const paint = Object.assign({}, l.paint);
        const layout = Object.assign({}, l.layout);
        const next = Object.assign({}, l, { paint: paint, layout: layout });
        if (l.type === 'background') paint['background-color'] = c.land;
        else if (l.id === 'building') {
          delete next.maxzoom; // it gave way to the 3D ones
          next.minzoom = 15;
          paint['fill-color'] = c.building;
          paint['fill-outline-color'] = c.buildingLine;
        } else if (l.type === 'fill') {
          paint['fill-color'] = fillColor(l.id, c);
          delete paint['fill-outline-color'];
        } else if (l.type === 'line') {
          paint['line-color'] = /^waterway/.test(l.id)
            ? c.water
            : /rail/.test(l.id)
              ? c.rail
              : /^boundary/.test(l.id)
                ? c.border
                : /^park/.test(l.id)
                  ? c.park
                  : /^aeroway/.test(l.id)
                    ? c.street
                    : roadColor(l.id, c);
        } else if (l.type === 'symbol' && layout['text-field'] && !/shield/.test(l.id)) {
          paint['text-color'] = textColor(l.id, c);
          paint['text-halo-color'] = c.halo;
          paint['text-halo-width'] = 1.4;
          layout['text-field'] = JSON.parse(
            JSON.stringify(layout['text-field']).replace(/name_en/g, 'name:es'),
          );
        }
        return next;
      });
    return Object.assign({}, style, { layers: layers });
  }

  // ---------- pins ----------

  // Lucide icons (ISC licence), 24×24 strokes.
  const GLYPHS = {
    food: 'M3 2v7c0 1.1.9 2 2 2h4a2 2 0 0 0 2-2V2M7 2v20M21 15V2a5 5 0 0 0-5 5v6c0 1.1.9 2 2 2h3Zm0 0v7',
    cup: 'M10 2v2M14 2v2M6 2v2M16 8a1 1 0 0 1 1 1v8a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1h14a4 4 0 1 1 0 8h-1',
    glass:
      'M8 22h8M7 10h10M12 15v7M12 15a5 5 0 0 0 5-5c0-2-.5-4-2-8H9c-1.5 4-2 6-2 8a5 5 0 0 0 5 5Z',
    bag: 'M6 2 3 6v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V6l-3-4ZM3 6h18M16 10a4 4 0 0 1-8 0',
  };
  const KINDS = {
    cafe: 'cup',
    bar: 'glass',
    pub: 'glass',
    biergarten: 'glass',
    bakery: 'bag',
    pastry: 'bag',
    convenience: 'bag',
  };

  // Images are drawn at three times their size on the map, sharp on any phone.
  const SCALE = 3;
  function draw(width, height, paint) {
    const c = document.createElement('canvas');
    c.width = width * SCALE;
    c.height = height * SCALE;
    const g = c.getContext('2d');
    g.scale(SCALE, SCALE);
    paint(g);
    return g.getImageData(0, 0, c.width, c.height);
  }

  function glyph(g, name, cx, cy, size) {
    g.save();
    g.translate(cx - size / 2, cy - size / 2);
    g.scale(size / 24, size / 24);
    g.strokeStyle = '#FFFFFF';
    g.lineWidth = 2.4;
    g.lineCap = 'round';
    g.lineJoin = 'round';
    g.stroke(new Path2D(GLYPHS[name]));
    g.restore();
  }

  // A small round badge: places without favourable information.
  function badgeImage(color, name) {
    return draw(24, 24, function (g) {
      g.beginPath();
      g.arc(12, 12, 10.5, 0, Math.PI * 2);
      g.fillStyle = '#FFFFFF';
      g.fill();
      g.beginPath();
      g.arc(12, 12, 9.25, 0, Math.PI * 2);
      g.fillStyle = color;
      g.fill();
      glyph(g, name, 12, 12, 11);
    });
  }

  // A teardrop pin whose point marks the place: gluten-free options, and the one tapped.
  function pinImage(color, name) {
    return draw(32, 41, function (g) {
      const outline = new Path2D(
        'M16 39C14.5 32 4 26.500 4 15a12 12 0 0 1 24 0C28 26.500 17.500 32 16 39Z',
      );
      g.shadowColor = 'rgba(0,0,0,0.35)';
      g.shadowBlur = 3 * SCALE;
      g.shadowOffsetY = SCALE;
      g.fillStyle = color;
      g.fill(outline);
      g.shadowColor = 'transparent';
      g.lineWidth = 1.5;
      g.strokeStyle = '#FFFFFF';
      g.stroke(outline);
      glyph(g, name, 16, 15, 14);
    });
  }

  function addImages() {
    Object.keys(COLORS).forEach(function (support) {
      Object.keys(GLYPHS).forEach(function (name) {
        const key = support + '-' + name;
        map.addImage('pin-' + key, pinImage(COLORS[support], name), { pixelRatio: SCALE });
        if (!FAVOURABLE[support]) {
          map.addImage('badge-' + key, badgeImage(COLORS[support], name), { pixelRatio: SCALE });
        }
      });
    });
  }

  // ---------- data ----------

  function passes(p) {
    if (filter === 'options') return !!FAVOURABLE[p.support];
    if (filter === 'dedicated') return p.support === 'DEDICATED_GLUTEN_FREE';
    return true;
  }

  function feature(p) {
    const support = COLORS[p.support] ? p.support : 'UNKNOWN';
    return {
      type: 'Feature',
      geometry: { type: 'Point', coordinates: [p.lng, p.lat] },
      properties: {
        id: p.id,
        name: p.name,
        support: support,
        icon: support + '-' + (KINDS[p.kind] || 'food'),
        // Lower goes first: a warning, then the best-known places.
        order: support === 'NO_GLUTEN_FREE_OPTIONS' ? -100 : -(p.rank || 0),
      },
    };
  }

  function find(id) {
    if (!id) return null;
    for (let i = 0; i < results.length; i++) if (results[i].id === id) return results[i];
    return area.get(id) || known.get(id) || null;
  }

  function render() {
    frame = 0;
    if (!ready) return;
    const list = showResults ? results.slice() : Array.from(area.values());
    if (!showResults) {
      known.forEach(function (p) {
        if (!area.has(p.id)) list.push(p);
      });
    }
    const good = [];
    const rest = [];
    list.forEach(function (p) {
      if (!passes(p)) return;
      (FAVOURABLE[p.support] ? good : rest).push(feature(p));
    });
    map.getSource('good').setData({ type: 'FeatureCollection', features: good });
    map.getSource('rest').setData({ type: 'FeatureCollection', features: rest });
    renderSelected();
  }

  function renderSelected() {
    if (!ready) return;
    const s = find(selected);
    map.getSource('sel').setData({ type: 'FeatureCollection', features: s ? [feature(s)] : [] });
  }

  // One redraw per frame, however many updates arrive.
  function schedule() {
    if (!frame) frame = requestAnimationFrame(render);
  }

  function renderMe() {
    if (!ready || !me) return;
    map.getSource('me').setData({ type: 'Point', coordinates: me });
  }

  // True when it dropped places: their areas have to be loaded again on return.
  function trim() {
    if (area.size <= KEEP_MAX || !map) return false;
    const c = map.getCenter();
    const far = Array.from(area.values())
      .map(function (p) {
        const dx = (p.lng - c.lng) * Math.cos((c.lat * Math.PI) / 180);
        const dy = p.lat - c.lat;
        return [dx * dx + dy * dy, p.id];
      })
      .sort(function (a, b) {
        return b[0] - a[0];
      });
    for (let i = 0; i < far.length && area.size > KEEP_AFTER_TRIM; i++) {
      if (far[i][1] !== selected) area.delete(far[i][1]);
    }
    return true;
  }

  // ---------- map ----------

  function report() {
    if (!handlers.onView) return;
    const b = map.getBounds();
    handlers.onView(b.getSouth(), b.getWest(), b.getNorth(), b.getEast(), map.getZoom());
  }

  function addLayers() {
    const c = palette();
    const empty = { type: 'FeatureCollection', features: [] };
    ['me', 'rest', 'good', 'sel'].forEach(function (id) {
      map.addSource(id, { type: 'geojson', data: empty });
    });
    // Towns and districts keep their names: the places go below them, the blue pins above.
    const firstTown = map.getStyle().layers.find(function (l) {
      return /^label_/.test(l.id);
    });
    const label = {
      'text-field': ['get', 'name'],
      'text-font': ['Noto Sans Regular'],
      'text-size': ['interpolate', ['linear'], ['zoom'], 13, 11, 17, 13],
      'text-max-width': 8,
      'text-line-height': 1.1,
      'text-justify': 'auto',
    };
    const halo = { 'text-halo-color': c.halo, 'text-halo-width': 1.4 };
    map.addLayer(
      {
        id: 'rest-pins',
        type: 'symbol',
        source: 'rest',
        minzoom: REST_MIN_ZOOM,
        layout: Object.assign({}, label, {
          'icon-image': ['concat', 'badge-', ['get', 'icon']],
          'icon-size': ['interpolate', ['linear'], ['zoom'], 12, 0.8, 16, 1],
          'symbol-sort-key': ['get', 'order'],
          'text-variable-anchor': ['left', 'right', 'top'],
          'text-radial-offset': 1.05,
          // Air between places from afar; up close all of them fit, named or not.
          'icon-padding': ['interpolate', ['linear'], ['zoom'], 12, 16, 15, 4, 17, 1],
          'text-padding': ['interpolate', ['linear'], ['zoom'], 12, 14, 15, 4, 17, 2],
          'text-optional': ['step', ['zoom'], false, 17, true],
        }),
        paint: Object.assign({}, halo, {
          'text-color': [
            'case',
            ['==', ['get', 'support'], 'NO_GLUTEN_FREE_OPTIONS'],
            c.noText,
            c.pinText,
          ],
        }),
      },
      firstTown && firstTown.id,
    );
    // Where she is: under the pins, so it never hides one.
    map.addLayer({
      id: 'me-halo',
      type: 'circle',
      source: 'me',
      paint: { 'circle-radius': 18, 'circle-color': '#1A73E8', 'circle-opacity': 0.18 },
    });
    map.addLayer({
      id: 'me-dot',
      type: 'circle',
      source: 'me',
      paint: {
        'circle-radius': 7,
        'circle-color': '#1A73E8',
        'circle-stroke-width': 2.5,
        'circle-stroke-color': '#FFFFFF',
      },
    });
    map.addLayer({
      id: 'good-pins',
      type: 'symbol',
      source: 'good',
      layout: Object.assign({}, label, {
        'icon-image': ['concat', 'pin-', ['get', 'icon']],
        'icon-anchor': 'bottom',
        'icon-size': ['interpolate', ['linear'], ['zoom'], 5, 0.55, 12, 0.85, 15, 1],
        // From afar there is no room for all; from a district's zoom none is hidden.
        'icon-allow-overlap': ['step', ['zoom'], false, 14, true],
        'symbol-sort-key': ['case', ['==', ['get', 'support'], 'DEDICATED_GLUTEN_FREE'], 0, 1],
        'text-field': ['step', ['zoom'], '', 12, ['get', 'name']],
        'text-font': ['Noto Sans Bold'],
        'text-anchor': 'top',
        'text-offset': [0, 0.1],
        'text-optional': true,
      }),
      paint: Object.assign({}, halo, { 'text-color': c.goodText }),
    });
    // The tapped place, larger and on top, always with its name.
    map.addLayer({
      id: 'sel-pin',
      type: 'symbol',
      source: 'sel',
      layout: Object.assign({}, label, {
        'icon-image': ['concat', 'pin-', ['get', 'icon']],
        'icon-anchor': 'bottom',
        'icon-allow-overlap': true,
        'icon-size': 1.35,
        'text-font': ['Noto Sans Bold'],
        'text-size': 14,
        'text-anchor': 'top',
        'text-offset': [0, 0.15],
        'text-allow-overlap': true,
      }),
      paint: Object.assign({}, halo, { 'text-color': c.place }),
    });
  }

  // A filter never leaves an empty map: it goes to the nearest places it lets through.
  function reveal() {
    if (!ready || showResults) return;
    if (filter === 'all') {
      if (map.getZoom() < REST_MIN_ZOOM) map.easeTo({ zoom: REST_MIN_ZOOM + 0.5, duration: 300 });
      return;
    }
    const box = map.getContainer();
    const c = map.getCenter();
    const narrow = Math.cos((c.lat * Math.PI) / 180);
    const places = Array.from(known.values()).filter(passes);
    const inView = places.some(function (p) {
      const at = map.project([p.lng, p.lat]);
      return (
        at.x > 0 &&
        at.x < box.clientWidth &&
        at.y > CLEAR.top &&
        at.y < box.clientHeight - CLEAR.bottom
      );
    });
    if (inView || !places.length) return;
    const far = function (p) {
      return Math.hypot((p.lng - c.lng) * narrow, p.lat - c.lat);
    };
    const b = new maplibregl.LngLatBounds(c, c);
    places
      .sort(function (p, q) {
        return far(p) - far(q);
      })
      .slice(0, REVEAL_NEAREST)
      .forEach(function (p) {
        b.extend([p.lng, p.lat]);
      });
    map.fitBounds(b, { padding: CLEAR, maxZoom: map.getZoom(), duration: 300 });
  }

  // The place under a finger: what it touches, or the nearest pin beside it.
  function placeAt(point) {
    const layers = { layers: ['sel-pin', 'good-pins', 'rest-pins'] };
    const exact = map.queryRenderedFeatures(point, layers);
    if (exact.length) return String(exact[0].properties.id);
    const near = map.queryRenderedFeatures(
      [
        [point.x - TAP_SLOP, point.y - TAP_SLOP],
        [point.x + TAP_SLOP, point.y + TAP_SLOP],
      ],
      layers,
    );
    let best = '';
    let least = Infinity;
    near.forEach(function (f) {
      const at = map.project(f.geometry.coordinates);
      const d = Math.hypot(at.x - point.x, at.y - point.y);
      if (d < least) {
        least = d;
        best = String(f.properties.id);
      }
    });
    return best;
  }

  function setStyle() {
    ready = false;
    map.setStyle(STYLE_URL, {
      diff: false,
      transformStyle: function (_, style) {
        return restyle(style);
      },
    });
  }

  window.seMap = {
    // Creates (or re-attaches) the map. `onMove(lat,lng,zoom,byUser)` fires after a
    // pan, `onView(south,west,north,east,zoom)` after every move (to load the area),
    // `onSelect(id)` when a pin is tapped ('' when the tap is on nothing).
    mount: function (el, lat, lng, zoom, onMove, onView, onSelect, onError) {
      handlers = { onMove: onMove, onView: onView, onSelect: onSelect };
      load()
        .then(function () {
          maplibregl.addProtocol('seoff', window.seOffline.protocol);
          if (map) {
            el.appendChild(map.getContainer());
            map.resize();
            return;
          }
          const container = document.createElement('div');
          container.className = 'map-canvas';
          el.appendChild(container);
          map = new maplibregl.Map({
            container: container,
            center: camera ? [camera.lng, camera.lat] : [lng, lat],
            zoom: camera ? camera.zoom : zoom,
            attributionControl: false,
            fadeDuration: 200,
            pitchWithRotate: false,
            dragRotate: false,
            maxPitch: 0,
            transformRequest: function (url) {
              return offline && /^https:/.test(url) ? { url: 'seoff://' + url } : undefined;
            },
          });
          camera = null;
          map.touchZoomRotate.disableRotation();
          // On the left: the location button is on the right.
          map.addControl(new maplibregl.AttributionControl({ compact: true }), 'bottom-left');
          // Again after a change between light and dark: the pins go with the style.
          map.on('style.load', function () {
            addImages();
            addLayers();
            ready = true;
            render();
            renderMe();
            // Only report position after the style exists, so the first search uses
            // the real camera and not a default city (and moves made while a new style
            // was loading are not lost).
            const c = map.getCenter();
            if (handlers.onMove) handlers.onMove(c.lat, c.lng, map.getZoom(), false);
            report();
          });
          setStyle();
          dark.addEventListener('change', setStyle);
          map.on('click', function (e) {
            if (ready && handlers.onSelect) handlers.onSelect(placeAt(e.point));
          });
          map.on('moveend', function (e) {
            if (!ready) return;
            report();
            if (!e.originalEvent) return; // the list only follows her own moves
            const c = map.getCenter();
            if (handlers.onMove) handlers.onMove(c.lat, c.lng, map.getZoom(), true);
          });
        })
        .catch(function () {
          if (onError) onError();
        });
    },
    // Every place with gluten-free options (same shape as `addArea`), kept for good.
    setKnown: function (json) {
      known.clear();
      JSON.parse(json).forEach(function (p) {
        known.set(p.id, p);
      });
      // The list is complete: a place that is no longer in it (a review of its chain)
      // must not keep a blue pin from an earlier load.
      area.forEach(function (p, id) {
        if (FAVOURABLE[p.support] && !known.has(id)) {
          area.set(id, Object.assign({}, p, { support: 'UNKNOWN', comments: false }));
        }
      });
      if (!showResults) schedule();
    },
    // Without connection: the saved area and places, if any. Resolves with when the area
    // was saved (0: none, only the places) or null when there is nothing on the phone.
    goOffline: async function () {
      const saved = await window.seOffline.saved().catch(function () {
        return {};
      });
      // The list of places with options is newer: it goes last, so a place that is no
      // longer in it does not come back with the old area.
      if (saved.area) this.addArea(saved.area.places);
      if (saved.known) this.setKnown(saved.known.places);
      if (!saved.area && !saved.known) return null;
      offline = true;
      if (map) setStyle();
      return saved.area ? saved.area.at : 0;
    },
    goOnline: function () {
      if (!offline) return;
      offline = false;
      if (map) setStyle();
    },
    // Saves what is on screen; `places` are its restaurants (JSON array).
    saveArea: async function (places, onProgress) {
      const b = map.getBounds();
      await window.seOffline.save(
        { south: b.getSouth(), west: b.getWest(), north: b.getNorth(), east: b.getEast() },
        places,
        onProgress,
      );
    },
    // Her position: the blue dot.
    setMe: function (lat, lng) {
      me = [lng, lat];
      renderMe();
    },
    // Adds the restaurants of a loaded area (JSON array of
    // {id,name,lat,lng,support,kind,rank}; older servers send no kind or rank).
    // Returns whether far places were dropped to make room.
    addArea: function (json) {
      JSON.parse(json).forEach(function (p) {
        area.set(p.id, p);
      });
      const trimmed = trim();
      if (!showResults) schedule();
      return trimmed;
    },
    // A place that has just changed (same shape): its pin and, if open, its card.
    update: function (json) {
      const p = JSON.parse(json);
      area.set(p.id, p);
      if (FAVOURABLE[p.support]) known.set(p.id, p);
      else known.delete(p.id);
      results = results.map(function (r) {
        return r.id === p.id ? p : r;
      });
      schedule();
      if (selected === p.id && handlers.onSelect) handlers.onSelect(p.id);
    },
    // The list's restaurants (same shape), shown instead of the area while
    // `useResults(true)`: a typed search, or a place the catalog does not cover.
    setResults: function (json) {
      results = JSON.parse(json);
      if (showResults) schedule();
    },
    useResults: function (on) {
      if (showResults === !!on) return;
      showResults = !!on;
      schedule();
    },
    // 'all' | 'options' | 'dedicated'.
    setFilter: function (value) {
      filter = value;
      schedule();
      reveal();
    },
    // A place the map knows (JSON, or '' when it does not): for the preview card.
    place: function (id) {
      const p = find(id);
      return p ? JSON.stringify(p) : '';
    },
    flyTo: function (lat, lng, zoom) {
      if (map) map.jumpTo({ center: [lng, lat], zoom: zoom || map.getZoom() });
      else camera = { lat: lat, lng: lng, zoom: zoom || 14 };
    },
    // Frames the given places (JSON array): the results of a typed search.
    fitPlaces: function (json) {
      const list = JSON.parse(json);
      if (!map || !list.length) return;
      const b = new maplibregl.LngLatBounds();
      list.forEach(function (p) {
        b.extend([p.lng, p.lat]);
      });
      map.fitBounds(b, { padding: 64, maxZoom: 15, duration: 0 });
    },
    select: function (id) {
      selected = id || '';
      renderSelected();
    },
    center: function () {
      if (!map) return null;
      const c = map.getCenter();
      return [c.lat, c.lng];
    },
  };
})();
