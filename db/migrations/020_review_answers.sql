-- What the person checked when eating there, and whether it made them ill. Additive:
-- older APIs ignore the columns and keep what they hold when they edit a review.
ALTER TABLE restaurant_gluten_reports ADD COLUMN IF NOT EXISTS separate_fryer boolean;
ALTER TABLE restaurant_gluten_reports ADD COLUMN IF NOT EXISTS separate_kitchen boolean;
ALTER TABLE restaurant_gluten_reports ADD COLUMN IF NOT EXISTS staff_aware boolean;
ALTER TABLE restaurant_gluten_reports ADD COLUMN IF NOT EXISTS felt_ill boolean NOT NULL DEFAULT false;
