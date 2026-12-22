-- The shares that Kite lists on NSE, replaced as a whole with each new list.
CREATE TABLE instrument (
    symbol TEXT PRIMARY KEY,
    token  INTEGER NOT NULL,
    name   TEXT NOT NULL
) STRICT;

CREATE TABLE instrument_list (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    fetched_at TEXT NOT NULL
) STRICT;

-- What has been asked for, without gaps, for each company. Days on which the
-- market was closed have no prices, so the prices alone cannot tell.
CREATE TABLE price_history (
    isin       TEXT PRIMARY KEY REFERENCES company (isin) ON DELETE CASCADE,
    symbol     TEXT NOT NULL,
    asked_from TEXT NOT NULL,
    asked_to   TEXT NOT NULL
) STRICT;

-- One response from the price source.
CREATE TABLE price_fetch (
    id         INTEGER PRIMARY KEY,
    isin       TEXT NOT NULL REFERENCES price_history (isin) ON DELETE CASCADE,
    source     TEXT NOT NULL,
    first_day  TEXT NOT NULL,
    last_day   TEXT NOT NULL,
    sha256     TEXT NOT NULL,
    byte_len   INTEGER NOT NULL,
    fetched_at TEXT NOT NULL
) STRICT;

CREATE INDEX price_fetch_isin ON price_fetch (isin);

CREATE TABLE price_bar (
    isin     TEXT NOT NULL REFERENCES price_history (isin) ON DELETE CASCADE,
    day      TEXT NOT NULL,
    open     TEXT NOT NULL,
    high     TEXT NOT NULL,
    low      TEXT NOT NULL,
    close    TEXT NOT NULL,
    volume   INTEGER NOT NULL,
    fetch_id INTEGER NOT NULL REFERENCES price_fetch (id) ON DELETE CASCADE,
    PRIMARY KEY (isin, day)
) STRICT, WITHOUT ROWID;

CREATE INDEX price_bar_fetch ON price_bar (fetch_id);

CREATE TABLE held_bar (
    isin     TEXT NOT NULL REFERENCES price_history (isin) ON DELETE CASCADE,
    day      TEXT NOT NULL,
    reason   TEXT NOT NULL,
    fetch_id INTEGER NOT NULL REFERENCES price_fetch (id) ON DELETE CASCADE,
    PRIMARY KEY (isin, day)
) STRICT, WITHOUT ROWID;

CREATE INDEX held_bar_fetch ON held_bar (fetch_id);
