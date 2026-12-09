-- plausible-rs: English names of regions (ISO 3166-2 codes such as `GB-ENG`) and cities
-- (GeoNames ids), for the region/city breakdowns. CE reads these from the `location`
-- library's GeoNames data; here they are recorded from the GeoIP database as visitors
-- arrive, so only places that have been seen are named.
CREATE TABLE location_names (
    code text PRIMARY KEY,
    name text NOT NULL
);
