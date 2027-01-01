-- The order the user gave to the lists of a playlist, each one whole. A list that is not here has the order of the
-- playlist. Beside the version, like the favourites.
CREATE TABLE IF NOT EXISTS placed (
  source INTEGER NOT NULL REFERENCES source ON DELETE CASCADE,
  kind INTEGER NOT NULL,             -- 0: the groups, 1: every channel, 2: the favourites, 3: the channels of a group
  list TEXT NOT NULL,                -- the name of that group, or nothing
  place INTEGER NOT NULL,
  name TEXT NOT NULL,                -- of a channel, known as in `favourite`, or of a group
  guide TEXT NOT NULL,
  nth INTEGER NOT NULL,
  PRIMARY KEY (source, kind, list, place)
) WITHOUT ROWID;
