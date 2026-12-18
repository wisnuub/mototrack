//! Places where riders go 100 km/h or faster, and who did. Shown as a warning:
//! slow down here.

use crate::{
    App,
    auth::User,
    error::{Result, not_found},
    maps::Area,
};
use axum::{
    Json, Router,
    extract::{Query, State},
    routing::get,
};
use chrono::{DateTime, Utc};
use moto_shared::{
    api::{SpeedSpot, Speeder, SpotDetail},
    geo::distance_m,
};
use serde::Deserialize;
use uuid::Uuid;

/// A point counts as speeding. Above 220 km/h it is a glitch, not a speed.
macro_rules! FAST {
    () => {
        "p.kmh >= 100 and p.kmh < 220"
    };
}
pub(crate) use FAST;

/// Spots are cells of this many degrees, about 550 m.
const CELL: f64 = 0.005;

pub fn router() -> Router<App> {
    Router::new()
        .route("/speeding", get(spots))
        .route("/speeding/spot", get(spot))
}

/// Each ride's fastest moment in each spot, as `pass`.
macro_rules! passes {
    () => {
        concat!(
            "with pass as (
               select distinct on (p.ride_id, 1, 2)
                      round(p.lat / 0.005) * 0.005 as la, round(p.lng / 0.005) * 0.005 as lo,
                      p.ride_id, r.user_id, p.kmh, p.at, p.lat, p.lng
               from ride_points p join rides r on r.id = p.ride_id
               where ",
            FAST!(),
            " and p.lat between $1 and $2 and p.lng between $3 and $4
                 and r.verdict in ('verified', 'unranked')
               order by p.ride_id, 1, 2, p.kmh desc
             ) "
        )
    };
}

#[derive(sqlx::FromRow)]
struct SpotRow {
    /// Where the fastest pass was, inside the cell.
    lat: f64,
    lng: f64,
    speeders: i64,
    passes: i64,
    top: f32,
    hours: Vec<i32>,
}

impl From<SpotRow> for SpeedSpot {
    fn from(r: SpotRow) -> Self {
        let mut hours = vec![0; 24];
        for h in r.hours {
            if let Some(n) = hours.get_mut(h as usize) {
                *n += 1;
            }
        }
        SpeedSpot {
            lat: r.lat,
            lng: r.lng,
            speeders: r.speeders,
            passes: r.passes,
            top_kmh: r.top,
            hours,
        }
    }
}

async fn load(app: &App, a: &Area) -> Result<Vec<SpeedSpot>> {
    let rows: Vec<SpotRow> = sqlx::query_as(concat!(
        passes!(),
        "select la, lo, (array_agg(lat order by kmh desc))[1] as lat, (array_agg(lng order by kmh desc))[1] as lng,
                count(distinct user_id) as speeders, count(*) as passes, max(kmh) as top,
                array_remove(array_agg(extract(hour from at at time zone 'Asia/Jakarta')::int), null) as hours
         from pass group by la, lo
         order by speeders desc, passes desc, top desc limit 200"
    ))
    .bind(a.s)
    .bind(a.n)
    .bind(a.w)
    .bind(a.e)
    .fetch_all(&app.db)
    .await?;
    Ok(rows.into_iter().map(SpeedSpot::from).collect())
}

/// One road makes a row of neighbouring cells; the worst one stands for it.
fn apart(spots: Vec<SpeedSpot>) -> Vec<SpeedSpot> {
    let mut kept: Vec<SpeedSpot> = vec![];
    for s in spots {
        if kept
            .iter()
            .all(|k| distance_m((k.lat, k.lng), (s.lat, s.lng)) > 1500.0)
        {
            kept.push(s);
        }
    }
    kept
}

/// The worst spots in an area, most riders first.
async fn spots(
    State(app): State<App>,
    User(_): User,
    Query(a): Query<Area>,
) -> Result<Json<Vec<SpeedSpot>>> {
    a.check(6.0)?;
    Ok(Json(apart(load(&app, &a).await?)))
}

#[derive(Deserialize)]
struct At {
    lat: f64,
    lng: f64,
}

#[derive(sqlx::FromRow)]
struct SpeederRow {
    user_id: Uuid,
    name: String,
    hidden: bool,
    avatar: Option<Uuid>,
    brand: Option<String>,
    model: Option<String>,
    kmh: f32,
    at: Option<DateTime<Utc>>,
    passes: i64,
}

/// One spot: when riders speed there and who, fastest first.
async fn spot(
    State(app): State<App>,
    User(_): User,
    Query(q): Query<At>,
) -> Result<Json<SpotDetail>> {
    let snap = |v: f64| (v / CELL).round() * CELL;
    let (la, lo) = (snap(q.lat), snap(q.lng));
    // Just around the cell, so rounding puts every point in the same one.
    let a = Area {
        s: la - CELL / 2.0 - 1e-9,
        n: la + CELL / 2.0 + 1e-9,
        w: lo - CELL / 2.0 - 1e-9,
        e: lo + CELL / 2.0 + 1e-9,
    };
    let spot = load(&app, &a)
        .await?
        .into_iter()
        .find(|s| (snap(s.lat) - la).abs() < 1e-6 && (snap(s.lng) - lo).abs() < 1e-6)
        .ok_or_else(not_found)?;
    let rows: Vec<SpeederRow> = sqlx::query_as(concat!(
        passes!(),
        ", mine as (
           select distinct on (user_id) user_id, kmh, at,
                  count(*) over (partition by user_id) as passes
           from pass where abs(la - $5) < 1e-6 and abs(lo - $6) < 1e-6
           order by user_id, kmh desc
         )
         select m.user_id, u.name, u.hof_hidden as hidden, av.id as avatar, b.brand, b.model,
                m.kmh, m.at, m.passes
         from mine m join users u on u.id = m.user_id
         left join avatars av on av.user_id = u.id
         left join bikes b on b.user_id = u.id and b.main
         order by m.kmh desc limit 100"
    ))
    .bind(a.s)
    .bind(a.n)
    .bind(a.w)
    .bind(a.e)
    .bind(la)
    .bind(lo)
    .fetch_all(&app.db)
    .await?;
    let hidden = rows.iter().filter(|r| r.hidden).count() as i64;
    Ok(Json(SpotDetail {
        spot,
        hidden,
        riders: rows
            .into_iter()
            .filter(|r| !r.hidden)
            .map(|r| Speeder {
                id: r.user_id,
                name: r.name,
                avatar: r.avatar,
                bike_brand: r.brand,
                bike: r.model,
                kmh: r.kmh,
                at: r.at.map(|t| t.timestamp_millis()),
                passes: r.passes,
            })
            .collect(),
    }))
}
