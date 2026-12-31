-- Films and episodes of the server kept on this PC. `folder` is the app's own: nothing else is ever deleted.
CREATE TABLE kept (
  id TEXT PRIMARY KEY,               -- of the film or the episode, on the server
  title TEXT NOT NULL,               -- the film again, or the series
  season INTEGER, number INTEGER,
  folder TEXT NOT NULL,
  state INTEGER NOT NULL DEFAULT 0,  -- 0 to fetch, 1 here, 2 to forget
  entry TEXT, revision INTEGER NOT NULL DEFAULT 0,  -- in the registry of the server
  version TEXT,                      -- of the bytes in the unfinished file
  size INTEGER NOT NULL DEFAULT 0,
  path TEXT,                         -- once it is whole
  since TEXT NOT NULL,               -- asked for, then finished
  told INTEGER NOT NULL DEFAULT 0,   -- the server knows that it is whole
  trouble TEXT
) WITHOUT ROWID;
