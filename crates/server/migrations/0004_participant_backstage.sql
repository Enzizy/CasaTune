-- Backstage: in the call, but left out of the livestream picture and sound.
ALTER TABLE space_participants ADD COLUMN backstage BOOLEAN NOT NULL DEFAULT FALSE;
