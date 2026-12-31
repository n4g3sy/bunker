-- One database for all sources. It holds addresses with logins in them: only its owner may read it.
CREATE TABLE source (
  id INTEGER PRIMARY KEY,
  kind INTEGER NOT NULL,             -- 0 playlist, 1 Xtream account, 2 guide
  name TEXT NOT NULL,
  place TEXT NOT NULL,               -- an address, or a path when `file` is 1
  file INTEGER NOT NULL DEFAULT 0,
  user TEXT, password TEXT,
  etag TEXT, modified TEXT,          -- what the server said of the copy we have
  refreshed INTEGER                  -- when this copy was made, seconds
);

CREATE TABLE channel (
  source INTEGER NOT NULL REFERENCES source ON DELETE CASCADE,
  place INTEGER NOT NULL,            -- in the order of the playlist
  name TEXT NOT NULL, address TEXT NOT NULL,
  guide_id TEXT, guide_name TEXT, number TEXT, logo TEXT,
  groups TEXT NOT NULL,              -- JSON
  shift INTEGER NOT NULL,            -- minutes
  catchup TEXT, catchup_source TEXT, catchup_days INTEGER,
  headers TEXT NOT NULL,             -- JSON
  PRIMARY KEY (source, place)
) WITHOUT ROWID;

CREATE TABLE station (
  id INTEGER PRIMARY KEY,
  source INTEGER NOT NULL REFERENCES source ON DELETE CASCADE,
  name TEXT NOT NULL,                -- its identifier in the guide
  names TEXT NOT NULL DEFAULT '[]',  -- JSON
  icon TEXT,
  UNIQUE (source, name)
);

-- In order and without overlaps, station by station.
CREATE TABLE programme (
  station INTEGER NOT NULL REFERENCES station ON DELETE CASCADE,
  start INTEGER NOT NULL, stop INTEGER,
  title TEXT NOT NULL, subtitle TEXT, about TEXT,
  categories TEXT,                   -- JSON
  icon TEXT,
  PRIMARY KEY (station, start)
) WITHOUT ROWID;
