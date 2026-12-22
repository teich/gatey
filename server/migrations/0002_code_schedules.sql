-- Add optional weekly hours schedule (JSON) to gate_codes.
-- NULL means "Any time" (24/7 within starts_at..controller_ends_at).

ALTER TABLE gate_codes ADD COLUMN schedule_json TEXT;
