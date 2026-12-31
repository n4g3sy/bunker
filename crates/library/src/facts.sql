-- What the walls are arranged by, and what the profile thinks of a title.
ALTER TABLE copy ADD COLUMN genres TEXT NOT NULL DEFAULT '';   -- one per line
ALTER TABLE copy ADD COLUMN rating REAL NOT NULL DEFAULT 0;    -- out of 10, 0 when nobody said
ALTER TABLE copy ADD COLUMN age TEXT NOT NULL DEFAULT '';      -- '12', 'PG-13'
ALTER TABLE copy ADD COLUMN rated INTEGER NOT NULL DEFAULT 0;  -- by the profile, from 1 to 10
-- The titles already here have none of it: the catalog is listed again at once.
DELETE FROM note WHERE name = 'listed';
