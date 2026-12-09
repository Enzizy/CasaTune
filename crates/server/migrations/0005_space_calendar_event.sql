-- Google Calendar event made for a scheduled session (email via Apps Script),
-- so deleting the session can cancel it.
ALTER TABLE spaces ADD COLUMN calendar_event_id TEXT;
