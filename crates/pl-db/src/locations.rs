//! English names of countries, regions (ISO 3166-2) and cities (GeoNames ids), the data
//! Plausible CE reads through its `location` library (plausible/location @ a89bf79, the
//! commit CE v3.2.2 pins). `scripts/gen_locations.py` compiles it into
//! `data/locations.tsv.gz`; [`seed`] copies it into `location_names` once per version, so
//! names cost Postgres disk rather than our RAM, and imported cities that no visitor's
//! GeoIP lookup ever named still resolve.
//!
//! `GEONAMES_SOURCE_FILE` (CE's variable) points at a bigger GeoNames city file in the same
//! `id<TAB>name<TAB>country` format; its cities are added on top of the bundled ones.

use std::io::{BufRead, BufReader, Read};

use sqlx::PgPool;

static BUNDLED: &[u8] = include_bytes!("../data/locations.tsv.gz");
const MARKER: &str = "~version";
/// Bumped when the seeded columns change, so existing databases are seeded again.
const FORMAT: &str = "2";

/// Loads the bundled names (and `GEONAMES_SOURCE_FILE`'s cities) into `location_names`
/// unless this exact data set was loaded before.
pub async fn seed(pool: &PgPool, geonames_source_file: Option<&str>) -> anyhow::Result<()> {
    let mut first = String::new();
    BufReader::new(flate2::read::GzDecoder::new(BUNDLED)).read_line(&mut first)?;
    let bundled_version = first
        .trim_end()
        .strip_prefix("~version\t")
        .unwrap_or("unknown")
        .to_string();
    let extra = match geonames_source_file.filter(|p| !p.trim().is_empty()) {
        Some(path) => {
            let meta = std::fs::metadata(path)?;
            let stamp = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            Some((path.to_string(), format!("{path}:{}:{stamp}", meta.len())))
        }
        None => None,
    };
    let version = match &extra {
        Some((_, stamp)) => format!("{bundled_version}/{FORMAT}+{stamp}"),
        None => format!("{bundled_version}/{FORMAT}"),
    };
    let current: Option<(String,)> =
        sqlx::query_as("SELECT name FROM location_names WHERE code = $1")
            .bind(MARKER)
            .fetch_optional(pool)
            .await?;
    if current.is_some_and(|(v,)| v == version) {
        return Ok(());
    }

    let mut lines = String::new();
    flate2::read::GzDecoder::new(BUNDLED).read_to_string(&mut lines)?;
    let mut buf = String::with_capacity(lines.len() + lines.len() / 16);
    for line in lines.lines().skip(1) {
        let mut f = line.split('\t');
        if let (Some(code), Some(name)) = (f.next(), f.next()) {
            push_row(&mut buf, code, name, f.next().unwrap_or(""));
        }
    }
    drop(lines);
    if let Some((path, _)) = &extra {
        let reader = BufReader::new(std::fs::File::open(path)?);
        for line in reader.lines() {
            let line = line?;
            let mut parts = line.split('\t');
            if let (Some(id), Some(name)) = (parts.next(), parts.next()) {
                if let Ok(id) = id.trim().parse::<u64>() {
                    push_row(
                        &mut buf,
                        &id.to_string(),
                        name,
                        parts.next().unwrap_or("").trim(),
                    );
                }
            }
        }
    }

    let started = std::time::Instant::now();
    let mut tx = pool.begin().await?;
    sqlx::query(
        "CREATE TEMP TABLE location_names_seed (code text, name text, country text) ON COMMIT DROP",
    )
    .execute(&mut *tx)
    .await?;
    let mut copy = tx
        .copy_in_raw("COPY location_names_seed (code, name, country) FROM STDIN")
        .await?;
    copy.send(buf.into_bytes()).await?;
    let rows = copy.finish().await?;
    sqlx::query(
        "INSERT INTO location_names (code, name, country)
         SELECT DISTINCT ON (code) code, name, country FROM location_names_seed ORDER BY code
         ON CONFLICT (code) DO UPDATE
         SET name = EXCLUDED.name,
             country = CASE WHEN EXCLUDED.country <> '' THEN EXCLUDED.country ELSE location_names.country END
         WHERE location_names.name <> EXCLUDED.name
            OR (EXCLUDED.country <> '' AND location_names.country <> EXCLUDED.country)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO location_names (code, name) VALUES ($1, $2)
         ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name",
    )
    .bind(MARKER)
    .bind(&version)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!(rows, %version, ms = started.elapsed().as_millis() as u64, "location names loaded");
    Ok(())
}

/// One `COPY ... FROM STDIN` text-format row.
fn push_row(buf: &mut String, code: &str, name: &str, country: &str) {
    let name = name.trim();
    if code.is_empty() || name.is_empty() {
        return;
    }
    for (i, field) in [code, name, country].into_iter().enumerate() {
        if i > 0 {
            buf.push('\t');
        }
        for c in field.chars() {
            match c {
                '\\' => buf.push_str("\\\\"),
                '\t' | '\n' | '\r' => buf.push(' '),
                c => buf.push(c),
            }
        }
    }
    buf.push('\n');
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_names() {
        use std::io::Read;
        let mut s = String::new();
        flate2::read::GzDecoder::new(super::BUNDLED)
            .read_to_string(&mut s)
            .unwrap();
        let get = |code: &str| {
            s.lines().find_map(|l| {
                l.strip_prefix(&format!("{code}\t"))
                    .map(|r| r.split('\t').next().unwrap().to_string())
            })
        };
        assert_eq!(get("5128581").as_deref(), Some("New York City"));
        assert_eq!(get("1735161").as_deref(), Some("Kuala Lumpur"));
        assert_eq!(get("IN-WB").as_deref(), Some("West Bengal"));
        assert_eq!(get("GB-ENG").as_deref(), Some("England"));
        assert_eq!(get("XK").as_deref(), Some("Kosovo"));
    }
}
