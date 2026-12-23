-- The form of a filing at the SEC, such as 10-K. Companies from other countries
-- use other forms, and other days on which their results are due. Results that
-- were stored before this have none, and are fetched again with the number of
-- shares and all debt, which a rating needs.
ALTER TABLE filing ADD COLUMN form TEXT;

-- What one euro cost, as the European Central Bank published it. Amounts in the
-- filings of companies from other countries are put next to prices with it.
CREATE TABLE exchange_rate (
    day        TEXT NOT NULL,
    currency   TEXT NOT NULL,
    per_euro   TEXT NOT NULL,
    sha256     TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    PRIMARY KEY (day, currency)
) STRICT, WITHOUT ROWID;
