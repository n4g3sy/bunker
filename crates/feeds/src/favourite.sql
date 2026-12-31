-- The channels with a star. A channel has no number of its own, so it is known by its name, its name in the guide, and
-- its place among the ones that share both.
-- It came after version 2 and does not raise it: a build that does not know this table can still open the file.
CREATE TABLE IF NOT EXISTS favourite (
  source INTEGER NOT NULL REFERENCES source ON DELETE CASCADE,
  name TEXT NOT NULL,
  guide TEXT NOT NULL,               -- empty when the playlist gives none
  nth INTEGER NOT NULL,
  PRIMARY KEY (source, name, guide, nth)
) WITHOUT ROWID;
