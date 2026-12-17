-- Everyone in one video (see src/composite.rs).

-- Where each stretch of a finished track sits on the take's recorded time:
-- [{"start", "at", "len", "black"}]. `start` is on the take's clock and `at`
-- inside the finished file, all in ms. NULL for tracks finished before this.
ALTER TABLE participant_recordings ADD COLUMN parts JSONB;

-- 0-100 while a combined video is being made, also when it's being made again
-- (the earlier one stays READY until then). NULL otherwise.
ALTER TABLE final_outputs ADD COLUMN progress INT;
ALTER TABLE final_outputs ADD COLUMN options JSONB;

-- One per take.
CREATE UNIQUE INDEX final_outputs_composite_idx ON final_outputs(recording_session_id)
    WHERE type = 'COMPOSITE' AND variant = 'RAW';
