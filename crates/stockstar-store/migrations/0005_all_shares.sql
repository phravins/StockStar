-- Every share on NSE, replaced as a whole with each new list.
CREATE TABLE listing (
    isin   TEXT PRIMARY KEY,
    symbol TEXT NOT NULL,
    name   TEXT NOT NULL,
    small  INTEGER NOT NULL,
    on_bse INTEGER NOT NULL
) STRICT;

CREATE INDEX listing_symbol ON listing (symbol);

CREATE TABLE listing_fetch (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    fetched_at TEXT NOT NULL
) STRICT;

-- The days on which the market was open, without gaps between the first and
-- the last one.
CREATE TABLE market_day (
    day TEXT PRIMARY KEY
) STRICT, WITHOUT ROWID;

-- Prices stored so far were not compared with BSE, so they are fetched again.
DELETE FROM price_history;

-- Whether the day had a price on BSE to compare with.
ALTER TABLE price_bar ADD COLUMN compared INTEGER NOT NULL DEFAULT 0;

-- Days on which the two exchanges were far apart, with no sign of which one is
-- wrong.
CREATE TABLE disputed_day (
    isin        TEXT NOT NULL REFERENCES price_history (isin) ON DELETE CASCADE,
    day         TEXT NOT NULL,
    close       TEXT NOT NULL,
    other_close TEXT NOT NULL,
    PRIMARY KEY (isin, day)
) STRICT, WITHOUT ROWID;
