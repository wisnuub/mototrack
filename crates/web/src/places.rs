//! Place search on OpenStreetMap data (Photon).

use crate::{map, nav::metres};
use moto_shared::{api::Place, geo::distance_m};
use serde::Deserialize;

#[derive(Deserialize)]
struct Photon {
    features: Vec<Feature>,
}
#[derive(Deserialize)]
struct Feature {
    properties: Props,
    geometry: Point,
}
#[derive(Deserialize)]
struct Point {
    coordinates: (f64, f64),
}
#[derive(Deserialize)]
struct Props {
    name: Option<String>,
    street: Option<String>,
    district: Option<String>,
    city: Option<String>,
    county: Option<String>,
    state: Option<String>,
}

/// A place and the line below its name.
pub type Hit = (Place, String);

/// What riders look for on the road: label, icon and OpenStreetMap tags.
pub const KINDS: [(&str, &str, &[&str]); 9] = [
    ("SPBU", "fuel", &["amenity:fuel"]),
    (
        "Makan",
        "utensils",
        &["amenity:restaurant", "amenity:fast_food"],
    ),
    ("Ngopi", "coffee", &["amenity:cafe"]),
    (
        "Bengkel",
        "wrench",
        &[
            "shop:motorcycle_repair",
            "shop:motorcycle",
            "shop:car_repair",
        ],
    ),
    ("Tambal ban", "circle-dot", &["shop:tyres"]),
    ("Ibadah", "moon-star", &["amenity:place_of_worship"]),
    ("ATM", "banknote", &["amenity:atm", "amenity:bank"]),
    (
        "Wisata",
        "camera",
        &["tourism:attraction", "tourism:viewpoint"],
    ),
    ("Menginap", "bed", &["tourism:hotel", "tourism:guest_house"]),
];

/// The service refuses a query that is not exactly right, so it is built from
/// pairs: gloo adds an empty one to addresses that already carry a query.
async fn ask(path: &str, query: Vec<(&str, String)>, fallback: &str) -> Option<Vec<Hit>> {
    let r: Photon = gloo_net::http::Request::get(&format!("https://photon.komoot.io/{path}"))
        .query(query.iter().map(|(k, v)| (*k, v.as_str())))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let place = |f: Feature| {
        let p = f.properties;
        let name = p
            .name
            .or_else(|| p.street.clone())
            .or_else(|| Some(fallback.to_string()).filter(|f| !f.is_empty()))?;
        let mut area: Vec<String> = [p.street, p.district, p.city.or(p.county), p.state]
            .into_iter()
            .flatten()
            .filter(|a| *a != name)
            .collect();
        area.dedup();
        let (lng, lat) = f.geometry.coordinates;
        let place = Place {
            name: name.chars().take(80).collect(),
            lat,
            lng,
        };
        Some((place, area.join(", ")))
    };
    Some(r.features.into_iter().filter_map(place).collect())
}

/// Prefers results near the visible map.
pub async fn find(q: &str) -> Option<Vec<Hit>> {
    let (lat, lng) = map::center();
    let query = vec![
        ("q", q.to_string()),
        ("limit", "10".into()),
        ("lat", format!("{lat:.2}")),
        ("lon", format!("{lng:.2}")),
        // Covers Indonesia.
        ("bbox", "94,-11.5,142,7".into()),
    ];
    ask("api/", query, "").await
}

/// Around the middle of the map, closest first, with the distance in front.
pub async fn nearby(kind: usize) -> Option<Vec<Hit>> {
    let (label, _, tags) = KINDS[kind];
    let at = map::center();
    let mut query = vec![
        ("lat", format!("{:.4}", at.0)),
        ("lon", format!("{:.4}", at.1)),
        ("radius", "15".into()),
        ("limit", "15".into()),
    ];
    query.extend(tags.iter().map(|t| ("osm_tag", t.to_string())));
    let mut hits = ask("reverse", query, label).await?;
    let far = |p: &Place| distance_m(at, (p.lat, p.lng));
    hits.sort_by(|a, b| far(&a.0).total_cmp(&far(&b.0)));
    for (p, area) in &mut hits {
        let sep = if area.is_empty() { "" } else { ", " };
        *area = format!("{}{sep}{area}", metres(far(p)));
    }
    Some(hits)
}

/// The road a spot lies on. Toll roads are left out: motorbikes may not use them.
pub async fn road_of(lat: f64, lng: f64) -> Option<Hit> {
    let mut query = vec![
        ("lat", format!("{lat:.5}")),
        ("lon", format!("{lng:.5}")),
        ("limit", "1".into()),
    ];
    for v in [
        "trunk",
        "primary",
        "secondary",
        "tertiary",
        "unclassified",
        "residential",
        "trunk_link",
        "primary_link",
        "secondary_link",
    ] {
        query.push(("osm_tag", format!("highway:{v}")));
    }
    ask("reverse", query, "").await?.into_iter().next()
}

/// Names a spot on the map.
pub async fn name_of(lat: f64, lng: f64) -> Option<Hit> {
    let query = vec![
        ("lat", format!("{lat:.5}")),
        ("lon", format!("{lng:.5}")),
        ("limit", "1".into()),
    ];
    let (p, area) = ask("reverse", query, "").await?.into_iter().next()?;
    Some((Place { lat, lng, ..p }, area))
}
