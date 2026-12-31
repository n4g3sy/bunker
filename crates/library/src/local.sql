-- Every video file of this PC, and what it is: a film, or an episode. `copy` and `episode` only have the best file of each.
CREATE TABLE local (
  path TEXT PRIMARY KEY,
  title TEXT NOT NULL,               -- key of the copy
  episode TEXT                       -- id of the episode of source 'pc'
) WITHOUT ROWID;
