-- Gluten-free options found on the web (`safeeat-server find-gluten-free`), always with
-- the page that says so. Additive: older APIs ignore both tables.
--   website:  the venue's own site mentions gluten-free options.
--   comments: a page where coeliacs say they ate gluten free there.
-- No foreign key: the weekly catalog import replaces its rows, and OSM ids are stable.
CREATE TABLE IF NOT EXISTS restaurant_web_sources (
  restaurant_id text NOT NULL,
  kind text NOT NULL CHECK (kind IN ('website', 'comments')),
  url text NOT NULL CHECK (url ~ '^https?://'),
  -- How the page calls the place, to look for it again next month.
  named text,
  checked_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (restaurant_id, kind, url)
);
-- Sites already read, with or without a result: an interrupted run goes on from there.
CREATE TABLE IF NOT EXISTS restaurant_web_checks (
  url text PRIMARY KEY,
  checked_at timestamptz NOT NULL DEFAULT now()
);
-- Places those pages recommend that OpenStreetMap lacks join the catalog (region 'web'),
-- at the position the official Spanish geocoder gives for their address.
ALTER TABLE restaurant_catalog DROP CONSTRAINT IF EXISTS restaurant_catalog_id_check;
ALTER TABLE restaurant_catalog ADD CONSTRAINT restaurant_catalog_id_check
  CHECK (id ~ '^(osm_[nwr]_[0-9]+|web_[0-9a-f]{16})$');
