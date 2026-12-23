-- The day on which past prices were found to be on a new scale, as after a
-- bonus. Results filed before that day may count fewer shares.
ALTER TABLE price_history ADD COLUMN rescaled_on TEXT;
