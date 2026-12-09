//! Port of `Plausible.Ingestion.Geolocation`: country, subdivisions and city from a
//! MaxMind-format database (MaxMind GeoLite2/GeoIP2 or DB-IP). The file is memory-mapped,
//! so its pages are kernel page cache that can be reclaimed, not heap.

use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, RwLock};

use maxminddb::{Mmap, Reader};
use serde::Deserialize;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Location {
    pub country_code: String,
    pub subdivision1_code: String,
    pub subdivision2_code: String,
    pub city_geoname_id: i32,
    /// English names from the database, stored in `location_names` for region/city labels.
    pub country_name: String,
    pub region_name: String,
    pub city_name: String,
}

#[derive(Deserialize, Default)]
struct Names<'a> {
    #[serde(borrow, default)]
    en: Option<&'a str>,
}

#[derive(Deserialize)]
struct Iso<'a> {
    #[serde(borrow, default)]
    iso_code: Option<&'a str>,
    #[serde(borrow, default)]
    names: Option<Names<'a>>,
}

#[derive(Deserialize, Default)]
struct CityRec<'a> {
    #[serde(default)]
    geoname_id: Option<u32>,
    #[serde(borrow, default)]
    names: Option<Names<'a>>,
}

#[derive(Deserialize)]
struct Record<'a> {
    #[serde(borrow, default)]
    country: Option<Iso<'a>>,
    #[serde(borrow, default)]
    subdivisions: Vec<Iso<'a>>,
    #[serde(borrow, default)]
    city: Option<CityRec<'a>>,
}

/// Countries upstream treats as unknown: worldwide, disputed, Tor exit node.
const IGNORED_COUNTRIES: &[&str] = &["ZZ", "XX", "T1"];

/// Swappable database handle so a refreshed download can replace it while serving.
#[derive(Default, Clone)]
pub struct Geo {
    reader: Arc<RwLock<Option<Arc<Reader<Mmap>>>>>,
}

impl Geo {
    pub fn load(&self, path: &Path) -> Result<(), String> {
        // SAFETY: the file is only replaced by renaming a new file over it, never written in place.
        let r =
            unsafe { Reader::open_mmap(path) }.map_err(|e| format!("{}: {e}", path.display()))?;
        *self.reader.write().unwrap() = Some(Arc::new(r));
        Ok(())
    }

    pub fn is_loaded(&self) -> bool {
        self.reader.read().unwrap().is_some()
    }

    pub fn lookup(&self, ip: &str) -> Option<Location> {
        let ip: IpAddr = ip.parse().ok()?;
        let reader = self.reader.read().unwrap().clone()?;
        let res = reader.lookup(ip).ok()?;
        let rec: Record = res.decode().ok()??;
        let en = |n: &Option<Names>| n.as_ref().and_then(|n| n.en).unwrap_or("").to_string();
        let country_name = rec
            .country
            .as_ref()
            .map(|c| en(&c.names))
            .unwrap_or_default();
        let country = rec
            .country
            .and_then(|c| c.iso_code)
            .filter(|c| !IGNORED_COUNTRIES.contains(c))?
            .to_string();
        let raw_city = rec.city.as_ref().and_then(|c| c.geoname_id).unwrap_or(0) as i32;
        let city_id = crate::city_overrides::get(raw_city);
        let sub = |i: usize| {
            rec.subdivisions
                .get(i)
                .and_then(|s| s.iso_code)
                .map(|code| format!("{country}-{code}"))
                .unwrap_or_default()
        };
        Some(Location {
            country_name,
            subdivision1_code: sub(0),
            subdivision2_code: sub(1),
            region_name: rec
                .subdivisions
                .first()
                .map(|s| en(&s.names))
                .unwrap_or_default(),
            city_geoname_id: city_id,
            // A district folded into its city must not label the city with its own name.
            city_name: if city_id == raw_city {
                rec.city.as_ref().map(|c| en(&c.names)).unwrap_or_default()
            } else {
                String::new()
            },
            country_code: country,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_test_database() {
        let geo = Geo::default();
        geo.load(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../test/priv/GeoLite2-City-Test.mmdb"
        )))
        .unwrap();
        // Address used by upstream's own geolocation tests.
        let loc = geo.lookup("2.125.160.216").unwrap();
        assert_eq!(loc.country_code, "GB");
        assert_eq!(loc.subdivision1_code, "GB-ENG");
        assert_eq!(loc.subdivision2_code, "GB-WBK");
        assert_eq!(loc.city_geoname_id, 2655045);
        assert_eq!(loc.region_name, "England");
        assert_eq!(loc.city_name, "Boxford");
        assert!(geo.lookup("127.0.0.1").is_none());
        assert!(geo.lookup("not an ip").is_none());
    }
}
