-- What ChatGPT copied from the label photos and pages of a product the rules left in
-- doubt (`product_lookup.rs`). Only the copies are kept: the answer is worked out again
-- by the current rules each time. Additive: older APIs ignore the table.
CREATE TABLE IF NOT EXISTS product_lookups (
  product_id text PRIMARY KEY REFERENCES products(id) ON DELETE CASCADE,
  -- [{photo, url, text, complete, gluten_words, same_barcode}]; NULL when it failed.
  evidence jsonb,
  checked_at timestamptz NOT NULL DEFAULT now()
);
