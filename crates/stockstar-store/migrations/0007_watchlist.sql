-- The companies on the watchlist of the dashboard.
CREATE TABLE watched (
    share TEXT PRIMARY KEY REFERENCES company (share) ON DELETE CASCADE
) STRICT;

-- The companies that are stored already start on it. Someone who fetched whole
-- exchanges did not choose each company, so then only those with results do.
INSERT INTO watched
SELECT share FROM company
WHERE EXISTS (SELECT 1 FROM filing WHERE filing.share = company.share)
    OR (SELECT COUNT(*) FROM company) <= 100;
