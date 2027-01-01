-- What came after the first version, for databases old and new.
CREATE TABLE IF NOT EXISTS tmdb_score (key TEXT PRIMARY KEY NOT NULL, score REAL, tmdbId INTEGER, fetchedAt INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS tmdb_title (key TEXT PRIMARY KEY NOT NULL, genres TEXT NOT NULL, popularity REAL NOT NULL, fetchedAt INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS recording (id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, providerId INTEGER NOT NULL, channelId INTEGER, channelName TEXT NOT NULL, channelLogo TEXT, title TEXT NOT NULL, description TEXT,
    scheduledStart INTEGER NOT NULL, scheduledEnd INTEGER NOT NULL, programmeStart INTEGER, actualStart INTEGER, actualEnd INTEGER, status TEXT NOT NULL, statusReason TEXT, location TEXT, bytes INTEGER NOT NULL,
    positionMs INTEGER NOT NULL, skipAsked INTEGER NOT NULL, episodeNum TEXT, ruleId INTEGER, episodeKey TEXT, serverId INTEGER, vodUrl TEXT);
CREATE INDEX IF NOT EXISTS index_recording_status ON recording (status);
CREATE TABLE IF NOT EXISTS record_rule (id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, providerId INTEGER NOT NULL, text TEXT NOT NULL, keyword INTEGER NOT NULL, channelId INTEGER, anyChannel INTEGER NOT NULL, categoryIds TEXT NOT NULL, server INTEGER NOT NULL,
    FOREIGN KEY(providerId) REFERENCES provider(id) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS index_record_rule_providerId ON record_rule (providerId);
CREATE TABLE IF NOT EXISTS record_seen (ruleId INTEGER NOT NULL, episode TEXT NOT NULL, PRIMARY KEY(ruleId, episode), FOREIGN KEY(ruleId) REFERENCES record_rule(id) ON DELETE CASCADE);
