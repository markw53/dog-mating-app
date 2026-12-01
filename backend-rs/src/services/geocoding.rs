//! Address → coordinates: postcodes.io first, then Nominatim with
//! progressively coarser queries, then a table of UK cities.

use serde_json::Value;
use std::time::Duration;

pub type Coords = (f64, f64);

const NOMINATIM_DELAY: Duration = Duration::from_millis(1100);

async fn geocode_postcode(http: &reqwest::Client, postcode: &str) -> Option<Coords> {
    let cleaned: String = postcode.split_whitespace().collect();
    if cleaned.is_empty() {
        return None;
    }
    let url = format!(
        "https://api.postcodes.io/postcodes/{}",
        url_escape(&cleaned)
    );
    let res = match http.get(url).timeout(Duration::from_secs(5)).send().await {
        Ok(res) => res,
        Err(err) => {
            tracing::warn!(error = %err, "postcodes.io geocoding failed");
            return None;
        }
    };
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return None; // invalid postcode — not worth logging
    }
    let body: Value = res.json().await.ok()?;
    if body["status"] != 200 {
        return None;
    }
    let lat = body["result"]["latitude"].as_f64().filter(|v| *v != 0.0)?;
    let lng = body["result"]["longitude"].as_f64().filter(|v| *v != 0.0)?;
    Some((lat, lng))
}

async fn geocode_nominatim(http: &reqwest::Client, query: &str) -> Option<Coords> {
    if query.trim().is_empty() {
        return None;
    }
    let result = http
        .get("https://nominatim.openstreetmap.org/search")
        .query(&[
            ("q", query),
            ("format", "json"),
            ("limit", "1"),
            ("countrycodes", "gb"),
        ])
        .header("User-Agent", "DogMate/1.0 (dog-breeding-website)")
        .timeout(Duration::from_secs(5))
        .send()
        .await;
    let body: Value = match result {
        Ok(res) => res.json().await.ok()?,
        Err(err) => {
            tracing::warn!(error = %err, "Nominatim geocoding failed");
            return None;
        }
    };
    let first = body.as_array()?.first()?;
    let lat = crate::js::parse_float(first.get("lat"));
    let lng = crate::js::parse_float(first.get("lon"));
    (!lat.is_nan() && !lng.is_nan()).then_some((lat, lng))
}

/// encodeURIComponent
fn url_escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn join(parts: &[Option<&str>]) -> String {
    parts
        .iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

pub async fn geocode_address(
    http: &reqwest::Client,
    address: Option<&str>,
    city: &str,
    county: Option<&str>,
    postcode: Option<&str>,
    country: &str,
) -> Option<Coords> {
    if let Some(pc) = postcode.filter(|p| !p.is_empty())
        && let Some(c) = geocode_postcode(http, pc).await
    {
        return Some(c);
    }
    if let Some(addr) = address.filter(|a| !a.is_empty()) {
        if let Some(c) = geocode_nominatim(
            http,
            &join(&[Some(addr), Some(city), county, Some(country)]),
        )
        .await
        {
            return Some(c);
        }
        tokio::time::sleep(NOMINATIM_DELAY).await;
    }
    if !city.is_empty() && county.is_some_and(|c| !c.is_empty()) {
        if let Some(c) = geocode_nominatim(http, &join(&[Some(city), county, Some(country)])).await
        {
            return Some(c);
        }
        tokio::time::sleep(NOMINATIM_DELAY).await;
    }
    if !city.is_empty()
        && let Some(c) = geocode_nominatim(http, &join(&[Some(city), Some(country)])).await
    {
        return Some(c);
    }
    tracing::debug!(city, ?county, ?postcode, "All geocoding strategies failed");
    None
}

const UK_CITIES: &[(&str, f64, f64)] = &[
    ("london", 51.5074, -0.1278),
    ("manchester", 53.4808, -2.2426),
    ("birmingham", 52.4862, -1.8904),
    ("leeds", 53.8008, -1.5491),
    ("glasgow", 55.8642, -4.2518),
    ("liverpool", 53.4084, -2.9916),
    ("edinburgh", 55.9533, -3.1883),
    ("bristol", 51.4545, -2.5879),
    ("sheffield", 53.3811, -1.4701),
    ("newcastle", 54.9783, -1.6178),
    ("nottingham", 52.9548, -1.1581),
    ("cardiff", 51.4816, -3.1791),
    ("belfast", 54.5973, -5.9301),
    ("leicester", 52.6369, -1.1398),
    ("coventry", 52.4068, -1.5197),
    ("bradford", 53.7960, -1.7594),
    ("southampton", 50.9097, -1.4044),
    ("portsmouth", 50.8198, -1.0880),
    ("brighton", 50.8225, -0.1372),
    ("plymouth", 50.3755, -4.1427),
    ("reading", 51.4543, -0.9781),
    ("derby", 52.9225, -1.4746),
    ("wolverhampton", 52.5870, -2.1288),
    ("swansea", 51.6214, -3.9436),
    ("aberdeen", 57.1497, -2.0943),
    ("cambridge", 52.2053, 0.1218),
    ("oxford", 51.7520, -1.2577),
    ("york", 53.9600, -1.0873),
    ("bath", 51.3811, -2.3590),
    ("exeter", 50.7184, -3.5339),
    ("norwich", 52.6309, 1.2974),
    ("chester", 53.1930, -2.8931),
    ("canterbury", 51.2802, 1.0789),
    ("dundee", 56.4620, -2.9707),
    ("inverness", 57.4778, -4.2247),
    ("worcester", 52.1936, -2.2216),
    ("gloucester", 51.8642, -2.2382),
    ("lincoln", 53.2307, -0.5406),
    ("peterborough", 52.5695, -0.2405),
    ("ipswich", 52.0567, 1.1482),
    ("stoke-on-trent", 53.0027, -2.1794),
    ("sunderland", 54.9069, -1.3838),
    ("hull", 53.7676, -0.3274),
    ("middlesbrough", 54.5742, -1.2350),
    ("blackpool", 53.8175, -3.0357),
    ("bolton", 53.5785, -2.4299),
    ("bournemouth", 50.7192, -1.8808),
    ("stockport", 53.4106, -2.1575),
    ("warrington", 53.3900, -2.5970),
    ("slough", 51.5105, -0.5950),
    ("luton", 51.8787, -0.4200),
    ("colchester", 51.8959, 0.8919),
    ("crawley", 51.1092, -0.1872),
    ("cheltenham", 51.8994, -2.0783),
];

pub fn fallback_coordinates(city: &str) -> Option<Coords> {
    let normalized = city.trim().to_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if let Some((_, lat, lng)) = UK_CITIES.iter().find(|(name, ..)| *name == normalized) {
        return Some((*lat, *lng));
    }
    UK_CITIES
        .iter()
        .find(|(name, ..)| normalized.contains(name) || name.contains(normalized.as_str()))
        .map(|(_, lat, lng)| (*lat, *lng))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback() {
        assert_eq!(fallback_coordinates(" London "), Some((51.5074, -0.1278)));
        assert_eq!(
            fallback_coordinates("Greater Manchester"),
            Some((53.4808, -2.2426))
        );
        assert_eq!(fallback_coordinates("Atlantis"), None);
    }
}
