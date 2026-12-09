-- Livestream option: show people with their camera off as a picture-and-name
-- tile (CasaTune's own stream layout page). Off by default.
ALTER TABLE live_streams ADD COLUMN show_camera_off BOOLEAN NOT NULL DEFAULT false;
