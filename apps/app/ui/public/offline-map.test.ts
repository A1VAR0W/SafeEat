import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';

it('saves the tiles that cover the box, at every zoom', () => {
  const page: { seOffline?: { tilesOf(box: object, zoom: number): number[][] } } = {};
  new Function('window', readFileSync(new URL('./offline-map.js', import.meta.url), 'utf8'))(page);
  const tilesOf = page.seOffline!.tilesOf;
  // Puerta del Sol: openstreetmap.org's tile 14/8023/6177.
  const point = { south: 40.4168, north: 40.4168, west: -3.7038, east: -3.7038 };
  const one = tilesOf(point, 14);
  expect(one).toHaveLength(15);
  expect(one[0]).toEqual([0, 0, 0]);
  expect(one[14]).toEqual([14, 8023, 6177]);
  // South is below north: a box a few streets wide takes its neighbours too.
  const wide = tilesOf({ south: 40.4, north: 40.44, west: -3.73, east: -3.68 }, 14);
  expect(wide.filter((t) => t[0] === 14).length).toBeGreaterThan(6);
});
