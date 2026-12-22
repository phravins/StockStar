-- Prices are now asked for by ISIN, so the list that matched symbols goes.
DROP TABLE instrument;
DROP TABLE instrument_list;
ALTER TABLE price_history DROP COLUMN symbol;
