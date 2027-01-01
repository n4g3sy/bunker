-- What is hidden without being chosen one by one. Beside the version too.
CREATE TABLE IF NOT EXISTS hidden_rule (
  source INTEGER PRIMARY KEY REFERENCES source ON DELETE CASCADE,
  copies INTEGER NOT NULL,           -- one copy of each channel is enough
  guide INTEGER NOT NULL,            -- so are the channels with a guide
  fresh INTEGER NOT NULL             -- groups that come later are hidden
);
-- The groups the playlist had once: any other is new.
CREATE TABLE IF NOT EXISTS seen_group (
  source INTEGER NOT NULL REFERENCES source ON DELETE CASCADE,
  name TEXT NOT NULL,
  PRIMARY KEY (source, name)
) WITHOUT ROWID;
