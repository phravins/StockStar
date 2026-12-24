-- Results that a data service has collected. They are not the filings of the
-- company, so they have tables of their own and are never mixed with them. A
-- new answer replaces the one before.
CREATE TABLE collected (
    share        TEXT PRIMARY KEY REFERENCES company (share) ON DELETE CASCADE,
    source       TEXT NOT NULL,
    basis        TEXT NOT NULL,
    entity_kind  TEXT NOT NULL,
    market_value TEXT,
    name         TEXT NOT NULL,
    sha256       TEXT NOT NULL,
    byte_len     INTEGER NOT NULL,
    fetched_at   TEXT NOT NULL
) STRICT;

CREATE TABLE collected_figure (
    id           INTEGER PRIMARY KEY,
    share        TEXT NOT NULL REFERENCES collected (share) ON DELETE CASCADE,
    metric       TEXT NOT NULL,
    period_start TEXT,
    period_end   TEXT NOT NULL,
    value        TEXT NOT NULL,
    currency     TEXT NOT NULL,
    tag          TEXT NOT NULL
) STRICT;

CREATE UNIQUE INDEX collected_figure_once
    ON collected_figure (share, metric, period_end, COALESCE(period_start, ''));

CREATE TABLE collected_held (
    id     INTEGER PRIMARY KEY,
    share  TEXT NOT NULL REFERENCES collected (share) ON DELETE CASCADE,
    metric TEXT NOT NULL,
    tag    TEXT NOT NULL,
    reason TEXT NOT NULL
) STRICT;

CREATE INDEX collected_held_share ON collected_held (share);

-- When a service was asked about a company last, also when it had nothing.
CREATE TABLE service_question (
    share    TEXT PRIMARY KEY REFERENCES company (share) ON DELETE CASCADE,
    asked_at TEXT NOT NULL
) STRICT;

-- Until when a service takes no more requests, because the free ones are used
-- up.
CREATE TABLE service_pause (
    source TEXT PRIMARY KEY,
    until  TEXT NOT NULL
) STRICT;
