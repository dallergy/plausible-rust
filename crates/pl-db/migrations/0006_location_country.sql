-- plausible-rs: the country of each city (and region), so the dashboard can show a flag
-- beside city rows as CE does. Filled at ingestion; empty until a place is seen again.
ALTER TABLE location_names ADD COLUMN country text NOT NULL DEFAULT '';
