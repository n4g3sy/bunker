-- The channels that were watched. By name: their place changes when the playlist is read again.
CREATE TABLE watched (
  source INTEGER NOT NULL REFERENCES source ON DELETE CASCADE,
  name TEXT NOT NULL,
  at INTEGER NOT NULL,               -- seconds
  PRIMARY KEY (source, name)
) WITHOUT ROWID;
