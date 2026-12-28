// The map without connection: one area saved on the phone (its map tiles and its
// restaurants), and the last list of places with gluten-free options, for a trip or a
// basement without coverage. Kept in IndexedDB; map.js reads the files back through the
// `seoff://` protocol only while there is no connection, so the usual map is untouched.
'use strict';
(function () {
  const STYLE_URL = 'https://tiles.openfreemap.org/styles/liberty';
  const FONTS = ['Noto Sans Regular', 'Noto Sans Bold', 'Noto Sans Italic'];
  // Basic Latin and Latin-1, Latin Extended-A and the typographic quotes and dashes.
  const RANGES = ['0-255', '256-511', '8192-8447'];
  const MAX_TILES = 400;
  const PARALLEL = 6;

  let opening = null;
  function open() {
    if (opening) return opening;
    opening = new Promise(function (resolve, reject) {
      const ask = indexedDB.open('safeeat-map', 1);
      ask.onupgradeneeded = function () {
        ask.result.createObjectStore('files');
        ask.result.createObjectStore('data');
      };
      ask.onsuccess = function () {
        resolve(ask.result);
      };
      ask.onerror = function () {
        opening = null;
        reject(ask.error);
      };
    });
    return opening;
  }

  // One transaction; resolves with the request's result once it is really stored.
  function run(store, mode, work) {
    return open().then(function (db) {
      return new Promise(function (resolve, reject) {
        const t = db.transaction(store, mode);
        const request = work(t.objectStore(store));
        t.oncomplete = function () {
          resolve(request && request.result);
        };
        t.onerror = t.onabort = function () {
          reject(t.error);
        };
      });
    });
  }
  const read = function (store, key) {
    return run(store, 'readonly', function (s) {
      return s.get(key);
    });
  };
  const write = function (store, key, value) {
    return run(store, 'readwrite', function (s) {
      return s.put(value, key);
    });
  };

  async function download(url) {
    const answer = await fetch(url);
    if (!answer.ok) throw new Error('map file ' + answer.status);
    return answer.arrayBuffer();
  }
  const asJson = function (buffer) {
    return JSON.parse(new TextDecoder().decode(buffer));
  };

  const column = function (lng, z) {
    return Math.floor(((lng + 180) / 360) * Math.pow(2, z));
  };
  const row = function (lat, z) {
    const r = (lat * Math.PI) / 180;
    return Math.floor(((1 - Math.asinh(Math.tan(r)) / Math.PI) / 2) * Math.pow(2, z));
  };
  // Every tile of the box at every zoom the source has: [z, x, y].
  function tilesOf(box, maxZoom) {
    const out = [];
    for (let z = 0; z <= maxZoom; z++) {
      for (let x = column(box.west, z); x <= column(box.east, z); x++) {
        for (let y = row(box.north, z); y <= row(box.south, z); y++) out.push([z, x, y]);
      }
    }
    return out;
  }

  // Everything the map asks for in that box, apart from the places.
  async function filesOf(box) {
    const styleFile = await download(STYLE_URL);
    const style = asJson(styleFile);
    const source = style.sources.openmaptiles.url;
    const sourceFile = await download(source);
    const tiles = asJson(sourceFile);
    const list = tilesOf(box, tiles.maxzoom || 14);
    if (list.length > MAX_TILES) throw new Error('too-big');
    const urls = list.map(function (t) {
      return tiles.tiles[0].replace('{z}', t[0]).replace('{x}', t[1]).replace('{y}', t[2]);
    });
    ['', '@2x'].forEach(function (density) {
      urls.push(style.sprite + density + '.json', style.sprite + density + '.png');
    });
    FONTS.forEach(function (font) {
      RANGES.forEach(function (range) {
        urls.push(style.glyphs.replace('{fontstack}', font).replace('{range}', range));
      });
    });
    const have = new Map([
      [STYLE_URL, styleFile],
      [source, sourceFile],
    ]);
    return { urls: urls, have: have };
  }

  window.seOffline = {
    tilesOf: tilesOf,
    // Saves the box ({south,west,north,east}) and its places (JSON array), replacing
    // the one saved before only once everything has arrived.
    save: async function (box, places, onProgress) {
      const wanted = await filesOf(box);
      const total = wanted.urls.length;
      const queue = wanted.urls.slice();
      const files = wanted.have;
      let done = 0;
      const worker = async function () {
        while (queue.length) {
          const url = queue.pop();
          files.set(url, await download(url));
          done += 1;
          onProgress(Math.round((done / total) * 100));
        }
      };
      await Promise.all(Array.from({ length: PARALLEL }, worker));
      await run('files', 'readwrite', function (s) {
        s.clear();
        let last = null;
        files.forEach(function (data, url) {
          last = s.put(data, url);
        });
        return last;
      });
      await write('data', 'area', { at: Date.now(), box: box, places: places });
      // So the phone does not drop it when it runs short of space (where it can say no).
      if (navigator.storage && navigator.storage.persist) navigator.storage.persist();
    },
    keepKnown: function (json) {
      return write('data', 'known', { at: Date.now(), places: json });
    },
    // {area, known}: each {at, places} or undefined.
    saved: async function () {
      return { area: await read('data', 'area'), known: await read('data', 'known') };
    },
    // MapLibre's protocol handler for `seoff://<url>`.
    protocol: async function (request) {
      const url = request.url.slice('seoff://'.length);
      const data = await read('files', url);
      if (!data) {
        // Outside the saved area there is simply no map.
        if (/\.pbf$/.test(url)) return { data: new ArrayBuffer(0) };
        throw new Error('not saved');
      }
      return { data: request.type === 'json' ? asJson(data) : data };
    },
  };
})();
