-- The guide that came with each playlist. Several playlists can share one. A playlist without a line here is from before
-- this table, and nobody knows; one whose guide is NULL has none.
-- It came after version 2 and does not raise it: a build that does not know this table can still open the file.
CREATE TABLE IF NOT EXISTS guide_of (
  source INTEGER PRIMARY KEY REFERENCES source ON DELETE CASCADE,
  guide INTEGER REFERENCES source ON DELETE SET NULL
);

-- Until then a guide had the name of its playlist, and came right after it.
INSERT OR IGNORE INTO guide_of
  SELECT p.id, min(g.id) FROM source AS p JOIN source AS g ON g.kind = 2 AND g.name = p.name AND g.id > p.id
  WHERE p.kind <> 2 AND NOT EXISTS
    (SELECT 1 FROM source AS n WHERE n.kind <> 2 AND n.name = p.name AND n.id > p.id AND n.id < g.id)
  GROUP BY p.id;
