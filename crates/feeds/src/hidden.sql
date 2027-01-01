-- What the user does not want to see of a playlist. Beside the version, like the favourites.
CREATE TABLE IF NOT EXISTS hidden_group (
  source INTEGER NOT NULL REFERENCES source ON DELETE CASCADE,
  name TEXT NOT NULL,
  PRIMARY KEY (source, name)
) WITHOUT ROWID;
-- Only the channels that differ from their groups: hidden in one that is shown, or shown in one that is hidden.
CREATE TABLE IF NOT EXISTS hidden_channel (
  source INTEGER NOT NULL REFERENCES source ON DELETE CASCADE,
  name TEXT NOT NULL,
  guide TEXT NOT NULL,
  nth INTEGER NOT NULL,
  hidden INTEGER NOT NULL,           -- 0: shown, 1: hidden, 2: shown whatever the rules say
  PRIMARY KEY (source, name, guide, nth)
) WITHOUT ROWID;
