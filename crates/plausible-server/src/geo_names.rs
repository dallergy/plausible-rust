//! Region and city names for breakdown rows (`visit:region_name`, `visit:city_name` in CE),
//! from `location_names` (CE's `location` data, seeded by `pl_db::locations`, plus GeoIP
//! names seen at ingestion). Like CE, an unknown region shows its code and an unknown city "N/A".

use pl_db::sqlx::PgPool;
use serde_json::{json, Value};

/// Adds `region_name` / `city_name` next to `region` / `city` in v1 breakdown results,
/// and `country_code` on city rows (for the flag CE shows beside each city).
pub async fn label(pool: &PgPool, prop: &str, results: &mut Value) {
    let (key, name_key) = match prop {
        "visit:region" => ("region", "region_name"),
        "visit:city" => ("city", "city_name"),
        _ => return,
    };
    let Some(rows) = results.as_array_mut() else {
        return;
    };
    let codes: Vec<String> = rows
        .iter()
        .filter_map(|r| r.get(key).and_then(Value::as_str).map(String::from))
        .collect();
    if codes.is_empty() {
        return;
    }
    let names: Vec<(String, String, String)> = pl_db::sqlx::query_as(
        "SELECT code, name, country FROM location_names WHERE code = ANY($1)",
    )
    .bind(&codes)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let names: std::collections::HashMap<String, (String, String)> =
        names.into_iter().map(|(c, n, cc)| (c, (n, cc))).collect();
    for r in rows.iter_mut() {
        let code = r.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        let (name, country) = match names.get(&code) {
            Some(nc) => nc.clone(),
            None if key == "city" => ("N/A".to_string(), String::new()),
            None => (code, String::new()),
        };
        if let Some(o) = r.as_object_mut() {
            o.insert(name_key.into(), json!(name));
            if key == "city" && !country.is_empty() {
                o.insert("country_code".into(), json!(country));
            }
        }
    }
}
