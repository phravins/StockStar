-- Dates are YYYY-MM-DD, times are HH:MM:SS and instants are RFC 3339 in UTC,
-- so text order is time order. Amounts are exact decimals kept as text,
-- because a floating point column would change them.

CREATE TABLE company (
    isin        TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    symbol      TEXT,
    entity_kind TEXT NOT NULL
) STRICT;

CREATE INDEX company_symbol ON company (symbol);

CREATE TABLE source_file (
    id         INTEGER PRIMARY KEY,
    kind       TEXT NOT NULL,
    file_name  TEXT NOT NULL,
    sha256     TEXT NOT NULL UNIQUE,
    byte_len   INTEGER NOT NULL,
    fetched_at TEXT NOT NULL
) STRICT;

-- A restated filing for the same company, basis and period end is a new
-- version. Earlier versions stay, so past views can be rebuilt.
CREATE TABLE filing (
    id             INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL UNIQUE REFERENCES source_file (id) ON DELETE CASCADE,
    isin           TEXT NOT NULL REFERENCES company (isin),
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
    UNIQUE (isin, basis, period_end, version)
) STRICT;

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
