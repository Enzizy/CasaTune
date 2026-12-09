-- Needed to restart a stream's Egress if its first start fails: the picture
-- quality it was started with, and how often it has been restarted.
ALTER TABLE live_streams
    ADD COLUMN quality TEXT NOT NULL DEFAULT 'p1080',
    ADD COLUMN start_retries INT NOT NULL DEFAULT 0;
