-- Shares are no longer all known by an ISIN: one that is listed in the United
-- States is known as US: and its symbol.
ALTER TABLE company RENAME COLUMN isin TO share;
ALTER TABLE price_history RENAME COLUMN isin TO share;
ALTER TABLE price_fetch RENAME COLUMN isin TO share;
ALTER TABLE price_bar RENAME COLUMN isin TO share;
ALTER TABLE held_bar RENAME COLUMN isin TO share;
ALTER TABLE disputed_day RENAME COLUMN isin TO share;

-- The lists of shares are fetched again, with the exchange of each share.
DROP TABLE listing;
CREATE TABLE listing (
    share    TEXT PRIMARY KEY,
    symbol   TEXT NOT NULL,
    name     TEXT NOT NULL,
    venue    TEXT NOT NULL,
    small    INTEGER NOT NULL,
    bse_code TEXT,
    -- The number of the company at the SEC of the United States.
    cik      INTEGER
) STRICT;

CREATE INDEX listing_symbol ON listing (symbol);
CREATE INDEX listing_bse_code ON listing (bse_code);

-- One list for India and one for the United States.
DROP TABLE listing_fetch;
CREATE TABLE listing_fetch (
    market     TEXT PRIMARY KEY,
    fetched_at TEXT NOT NULL
) STRICT;

-- The price on BSE is now kept beside the one on NSE. The stored prices lack
-- it, so they are fetched again.
DELETE FROM price_history;
ALTER TABLE price_bar DROP COLUMN compared;
ALTER TABLE price_bar ADD COLUMN other_close TEXT;

-- The day from which prices are still wanted, if the source did not give all.
ALTER TABLE price_history ADD COLUMN wanted_from TEXT;

-- One file from the SEC holds all filings of a company, so a file can now
-- have many. A table cannot lose a rule, so the filings move to a new one,
-- and what refers to them waits aside.
CREATE TEMP TABLE filing_aside AS SELECT * FROM filing;
CREATE TEMP TABLE figure_aside AS SELECT * FROM figure;
CREATE TEMP TABLE held_aside AS SELECT * FROM held_fact;
DROP TABLE held_fact;
DROP TABLE figure;
DROP TABLE filing;

CREATE TABLE filing (
    id             INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file (id) ON DELETE CASCADE,
    -- The number of the filing in a file with many of them.
    accession      TEXT,
    share          TEXT NOT NULL REFERENCES company (share),
    isin_origin    TEXT NOT NULL,
    basis          TEXT NOT NULL,
    standard       TEXT NOT NULL,
    audited        INTEGER,
    period_start   TEXT,
    period_end     TEXT NOT NULL,
    filed_date     TEXT NOT NULL,
    filed_time     TEXT,
    filed_origin   TEXT NOT NULL,
    version        INTEGER NOT NULL,
    UNIQUE (share, basis, period_end, version)
) STRICT;

CREATE UNIQUE INDEX filing_once ON filing (source_file_id, COALESCE(accession, ''));

CREATE TABLE figure (
    id           INTEGER PRIMARY KEY,
    filing_id    INTEGER NOT NULL REFERENCES filing (id) ON DELETE CASCADE,
    metric       TEXT NOT NULL,
    period_start TEXT,
    period_end   TEXT NOT NULL,
    value        TEXT NOT NULL,
    currency     TEXT NOT NULL,
    tag          TEXT NOT NULL
) STRICT;

CREATE UNIQUE INDEX figure_once
    ON figure (filing_id, metric, period_end, COALESCE(period_start, ''));

CREATE TABLE held_fact (
    id        INTEGER PRIMARY KEY,
    filing_id INTEGER NOT NULL REFERENCES filing (id) ON DELETE CASCADE,
    metric    TEXT NOT NULL,
    tag       TEXT NOT NULL,
    reason    TEXT NOT NULL
) STRICT;

CREATE INDEX held_fact_filing ON held_fact (filing_id);

INSERT INTO filing (id, source_file_id, share, isin_origin, basis, standard, audited,
    period_start, period_end, filed_date, filed_time, filed_origin, version)
SELECT id, source_file_id, isin, isin_origin, basis, standard, audited,
    period_start, period_end, filed_date, filed_time, filed_origin, version
FROM filing_aside;
INSERT INTO figure SELECT * FROM figure_aside;
INSERT INTO held_fact SELECT * FROM held_aside;
DROP TABLE filing_aside;
DROP TABLE figure_aside;
DROP TABLE held_aside;

-- The latest results of a company whose figures the SEC does not give as data.
CREATE TABLE newer_filing (
    share      TEXT PRIMARY KEY REFERENCES company (share),
    form       TEXT NOT NULL,
    period_end TEXT NOT NULL,
    filed_date TEXT NOT NULL
) STRICT;
