-- Matches, and what the user follows. Nothing here is secret.
CREATE TABLE league (
  id TEXT PRIMARY KEY,               -- 's:600~l:700', ESPN's
  sport TEXT NOT NULL, name TEXT NOT NULL,
  names TEXT NOT NULL,               -- other names, JSON
  logo TEXT, logo_dark TEXT,
  path TEXT                          -- where its teams are listed
) WITHOUT ROWID;

CREATE TABLE team (
  id TEXT PRIMARY KEY,               -- 's:600~t:331'
  sport TEXT NOT NULL, name TEXT NOT NULL,
  aliases TEXT NOT NULL, nicknames TEXT NOT NULL,  -- JSON
  code TEXT, color TEXT, logo TEXT, logo_dark TEXT
) WITHOUT ROWID;

CREATE TABLE member (
  league TEXT NOT NULL REFERENCES league, team TEXT NOT NULL REFERENCES team,
  PRIMARY KEY (league, team)
) WITHOUT ROWID;

CREATE TABLE match (
  id TEXT PRIMARY KEY, espn INTEGER,
  board TEXT NOT NULL, day TEXT NOT NULL,  -- the answer it came in
  league TEXT NOT NULL REFERENCES league,
  home TEXT NOT NULL REFERENCES team, away TEXT NOT NULL REFERENCES team,
  start INTEGER NOT NULL, stop INTEGER NOT NULL,
  timed INTEGER NOT NULL,            -- 0: only the day is known
  stage TEXT, state INTEGER NOT NULL, detail TEXT,
  home_score TEXT, away_score TEXT
) WITHOUT ROWID;
CREATE INDEX match_start ON match (start);
CREATE INDEX match_day ON match (board, day);

-- Leagues and teams. Switched off, one stays in the list without filtering anything.
CREATE TABLE followed (
  id TEXT PRIMARY KEY, team INTEGER NOT NULL, active INTEGER NOT NULL
) WITHOUT ROWID;

-- When each thing was asked: `tried` also when it failed.
CREATE TABLE asked (what TEXT PRIMARY KEY, answered INTEGER, tried INTEGER NOT NULL) WITHOUT ROWID;
