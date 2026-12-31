-- What came after the first version, for databases old and new.
CREATE TABLE IF NOT EXISTS tmdb_score (key TEXT PRIMARY KEY NOT NULL, score REAL, tmdbId INTEGER, fetchedAt INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS tmdb_title (key TEXT PRIMARY KEY NOT NULL, genres TEXT NOT NULL, popularity REAL NOT NULL, fetchedAt INTEGER NOT NULL) WITHOUT ROWID;
