-- One database per profile. A copy is a title as one source knows it; the same film on Silo and on this PC is two
-- copies with one key, and one poster.
CREATE TABLE copy (
  source TEXT NOT NULL,              -- 'silo' or 'pc'
  id TEXT NOT NULL,
  key TEXT NOT NULL,                 -- 'tmdb:movie:603', or 'silo:<id>' when nothing better is known
  kind INTEGER NOT NULL,             -- 0 film, 1 series
  title TEXT NOT NULL,
  made_by TEXT NOT NULL DEFAULT '',  -- director, or creators
  year INTEGER NOT NULL DEFAULT 0,
  minutes REAL NOT NULL DEFAULT 0,
  overview TEXT NOT NULL DEFAULT '',
  added TEXT NOT NULL DEFAULT '',    -- RFC 3339, UTC
  poster TEXT, backdrop TEXT, logo TEXT,
  path TEXT,                         -- the file, on this PC
  wanted INTEGER NOT NULL DEFAULT 0,
  liked INTEGER NOT NULL DEFAULT 0,
  seen INTEGER NOT NULL DEFAULT 0,
  detail TEXT,                       -- what the title page adds, JSON
  round INTEGER NOT NULL DEFAULT 0,  -- of the last full listing that had it
  PRIMARY KEY (source, id)
) WITHOUT ROWID;
CREATE INDEX copy_key ON copy (key);

CREATE TABLE season (
  source TEXT NOT NULL, series TEXT NOT NULL, number INTEGER NOT NULL,
  id TEXT NOT NULL, title TEXT NOT NULL, poster TEXT,
  PRIMARY KEY (source, series, number)
) WITHOUT ROWID;

CREATE TABLE episode (
  source TEXT NOT NULL, id TEXT NOT NULL, series TEXT NOT NULL,
  season INTEGER NOT NULL, number INTEGER NOT NULL,
  title TEXT NOT NULL, overview TEXT NOT NULL DEFAULT '', minutes REAL NOT NULL DEFAULT 0,
  still TEXT, aired TEXT, path TEXT,
  PRIMARY KEY (source, id)
) WITHOUT ROWID;
CREATE INDEX episode_series ON episode (source, series, season, number);

CREATE TABLE person (id TEXT PRIMARY KEY, name TEXT NOT NULL, photo TEXT) WITHOUT ROWID;
CREATE TABLE credit (
  source TEXT NOT NULL, title TEXT NOT NULL, place INTEGER NOT NULL,
  person TEXT NOT NULL, role TEXT NOT NULL,
  PRIMARY KEY (source, title, place)
) WITHOUT ROWID;
CREATE INDEX credit_person ON credit (person);

-- Where a film or an episode was left. `sent` is 0 until the server knows.
CREATE TABLE progress (
  id TEXT PRIMARY KEY, position REAL NOT NULL, duration REAL NOT NULL,
  done INTEGER NOT NULL, updated TEXT NOT NULL, sent INTEGER NOT NULL DEFAULT 1
) WITHOUT ROWID;

-- What to go on with, in the order of the server: a film, or the current episode of a series.
CREATE TABLE resume (
  place INTEGER PRIMARY KEY, title TEXT NOT NULL,
  episode TEXT, season INTEGER, number INTEGER, position REAL NOT NULL, duration REAL NOT NULL
);

-- Answers kept whole: requests, what comes out soon, dates of the last listings.
CREATE TABLE note (name TEXT PRIMARY KEY, body TEXT NOT NULL) WITHOUT ROWID;
