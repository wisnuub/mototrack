//! Motorcycle routing, saved routes and the map of popular roads.

use crate::{
    App,
    auth::{User, clean_name},
    error::{Error, Result, bad, not_found},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post},
};
use moto_shared::{
    api::{HeatCell, Place},
    geo::valid_latlng,
    route::*,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const MAX_PLANS: i64 = 50;
const FRESH: Duration = Duration::from_secs(3600);

pub fn router() -> Router<App> {
    Router::new()
        .route("/route", post(route))
        .route("/plans", get(plans).post(save))
        .route("/plans/{id}", delete(remove))
        .route("/heat", get(heat))
        .route("/road/avoid", get(avoid))
}

/// Spots a guided rider checks the route ahead against; one on the way means
/// asking for a live route, which goes around it.
async fn avoid(
    State(app): State<App>,
    User(_): User,
    Query(a): Query<Area>,
) -> Result<Json<Vec<(f64, f64)>>> {
    a.check(3.0)?;
    Ok(Json(
        crate::events::avoid_spots(&app, a.s, a.w, a.n, a.e).await?,
    ))
}

/// Talks to a Valhalla server.
pub struct Maps {
    pub url: String,
    recent: Mutex<HashMap<String, (Instant, Route)>>,
    /// The public server asks for one request at a time.
    turn: tokio::sync::Mutex<()>,
}

impl Default for Maps {
    fn default() -> Self {
        Self {
            url: std::env::var("VALHALLA_URL")
                .unwrap_or_else(|_| "https://valhalla1.openstreetmap.de".into()),
            recent: Default::default(),
            turn: Default::default(),
        }
    }
}

#[derive(Deserialize)]
struct Answer {
    trip: Trip,
}
#[derive(Deserialize)]
struct Trip {
    legs: Vec<TripLeg>,
}
#[derive(Deserialize)]
struct TripLeg {
    shape: String,
    maneuvers: Vec<Maneuver>,
}
#[derive(Deserialize)]
struct Maneuver {
    r#type: u8,
    #[serde(default)]
    street_names: Vec<String>,
    /// Kilometres.
    length: f64,
    time: f64,
    begin_shape_index: usize,
    roundabout_exit_count: Option<u8>,
}

/// Numbers from Valhalla's `DirectionsLeg_Maneuver_Type`. None for changes
/// that need no action from the rider.
fn turn(m: &Maneuver, leg: usize) -> Option<Turn> {
    Some(match m.r#type {
        1..=3 => Turn::Start,
        4..=6 => Turn::Stop(leg),
        9 | 18 => Turn::SlightRight,
        10 => Turn::Right,
        11 => Turn::SharpRight,
        12 | 13 => Turn::UTurn,
        14 => Turn::SharpLeft,
        15 => Turn::Left,
        16 | 19 => Turn::SlightLeft,
        20 | 23 => Turn::KeepRight,
        21 | 24 => Turn::KeepLeft,
        25 | 37 | 38 => Turn::Merge,
        26 => Turn::Roundabout(m.roundabout_exit_count.unwrap_or(1)),
        28 => Turn::Ferry,
        _ => return None,
    })
}

fn convert(a: Answer) -> Route {
    let mut line: Vec<(f64, f64)> = vec![];
    let mut r = Route {
        line: String::new(),
        km: 0.0,
        secs: 0.0,
        legs: vec![],
        steps: vec![],
    };
    for (i, leg) in a.trip.legs.into_iter().enumerate() {
        let shape = decode(&leg.shape);
        // Legs share the point they meet at.
        let offset = line.len().saturating_sub(1);
        line.extend(shape.into_iter().skip((i > 0) as usize));
        let mut sum = Leg { km: 0.0, secs: 0.0 };
        let mut after_roundabout = false;
        for m in leg.maneuvers {
            sum.km += m.length;
            sum.secs += m.time;
            // Some roads only carry a number, which means nothing out loud.
            let named = |s: &&String| s.chars().filter(|c| c.is_alphabetic()).count() > 2;
            let street = m.street_names.iter().find(named).cloned();
            let exit = std::mem::take(&mut after_roundabout) && m.r#type == 27;
            let kind = turn(&m, i).filter(|t| i == 0 || *t != Turn::Start);
            match (kind, r.steps.last_mut()) {
                (Some(turn), _) => {
                    after_roundabout = matches!(turn, Turn::Roundabout(_));
                    r.steps.push(Step {
                        at: offset + m.begin_shape_index,
                        street: street.filter(|_| !matches!(turn, Turn::Stop(_))),
                        turn,
                        secs: m.time,
                    });
                }
                (None, Some(last)) => {
                    last.secs += m.time;
                    // "Keluar ke Jalan Imam Bonjol" instead of counting exits.
                    if exit && street.is_some() {
                        last.street = street;
                    }
                }
                (None, None) => {}
            }
        }
        r.km += sum.km;
        r.secs += sum.secs;
        r.legs.push(sum);
    }
    for s in &mut r.steps {
        s.at = s.at.min(line.len().saturating_sub(1));
    }
    r.line = encode(&line);
    r
}

fn fetch(url: &str, points: &[(f64, f64)], avoid: &[(f64, f64)]) -> Result<Route> {
    let body = json!({
        "locations": points.iter().map(|p| json!({"lat": p.0, "lon": p.1})).collect::<Vec<_>>(),
        "exclude_locations": avoid.iter().map(|p| json!({"lat": p.0, "lon": p.1})).collect::<Vec<_>>(),
        "costing": "motorcycle",
        // Motorcycles are banned from toll roads in Indonesia.
        "costing_options": {"motorcycle": {"exclude_tolls": true, "use_tolls": 0, "use_highways": 0.1}},
        "units": "kilometers",
    });
    let mut res = ureq::post(format!("{url}/route"))
        .config()
        .timeout_global(Some(Duration::from_secs(25)))
        .http_status_as_error(false)
        .build()
        .header("user-agent", "route-client/1.0")
        .send_json(&body)
        .map_err(|e| {
            tracing::warn!("routing: {e}");
            busy()
        })?;
    if res.status().is_success() {
        let a = res
            .body_mut()
            .with_config()
            .limit(30 << 20)
            .read_json::<Answer>()?;
        let r = convert(a);
        if r.steps.is_empty() {
            return Err(busy());
        }
        return Ok(r);
    }
    let e: serde_json::Value = res.body_mut().read_json().unwrap_or_default();
    tracing::warn!("routing: {} {e}", res.status());
    Err(match e["error_code"].as_i64() {
        Some(154) => bad("Rutenya terlalu panjang. Bagi jadi beberapa rute."),
        Some(170 | 171 | 441..=445) => {
            bad("Tidak ada jalan untuk motor ke titik itu. Geser titiknya ke dekat jalan.")
        }
        _ => busy(),
    })
}

fn busy() -> Error {
    Error::Client(
        StatusCode::BAD_GATEWAY,
        "Layanan rute sedang tidak bisa dihubungi, coba lagi sebentar".into(),
    )
}

/// Reported closed, jammed or flooded roads near a route that is ridden now.
async fn avoid_near(app: &App, points: &[(f64, f64)]) -> Result<Vec<(f64, f64)>> {
    const PAD: f64 = 0.05;
    let fold = |f: fn(f64, f64) -> f64, pick: fn(&(f64, f64)) -> f64, start: f64| {
        points.iter().map(pick).fold(start, f)
    };
    let (s, n) = (
        fold(f64::min, |p| p.0, 90.0),
        fold(f64::max, |p| p.0, -90.0),
    );
    let (w, e) = (
        fold(f64::min, |p| p.1, 180.0),
        fold(f64::max, |p| p.1, -180.0),
    );
    if n - s > 3.0 || e - w > 3.0 {
        return Ok(vec![]);
    }
    crate::events::avoid_spots(app, s - PAD, w - PAD, n + PAD, e + PAD).await
}

async fn find(app: &App, user: Uuid, q: RouteQuery) -> Result<Route> {
    let points = q.points;
    if !(2..=MAX_STOPS).contains(&points.len()) {
        return Err(bad(format!("Rute butuh 2 sampai {MAX_STOPS} titik")));
    }
    if !points.iter().all(|p| valid_latlng(p.0, p.1)) {
        return Err(bad("Lokasi tidak valid"));
    }
    let avoid = if q.live {
        avoid_near(app, &points).await?
    } else {
        vec![]
    };
    let key = points
        .iter()
        .chain([(0.0, 0.0)].iter().filter(|_| !avoid.is_empty()))
        .chain(&avoid)
        .map(|p| format!("{:.5},{:.5};", p.0, p.1))
        .collect::<String>();
    let cached = |maps: &Maps| {
        let mut m = maps.recent.lock().unwrap();
        m.retain(|_, (at, _)| at.elapsed() < FRESH);
        m.get(&key).map(|(_, r)| r.clone())
    };
    if let Some(r) = cached(&app.maps) {
        return Ok(r);
    }
    let limit = format!("route:{user}");
    app.limiter.check(&limit, 150)?;
    app.limiter.hit(&limit);
    let _turn = app.maps.turn.lock().await;
    if let Some(r) = cached(&app.maps) {
        return Ok(r);
    }
    let url = app.maps.url.clone();
    let r = tokio::task::spawn_blocking(move || {
        // Going around a report is a wish: with no road left, take the usual one.
        match fetch(&url, &points, &avoid) {
            Err(_) if !avoid.is_empty() => fetch(&url, &points, &[]),
            r => r,
        }
    })
    .await??;
    let mut m = app.maps.recent.lock().unwrap();
    if m.len() >= 300 {
        m.clear();
    }
    m.insert(key, (Instant::now(), r.clone()));
    Ok(r)
}

async fn route(
    State(app): State<App>,
    User(me): User,
    Json(q): Json<RouteQuery>,
) -> Result<Json<Route>> {
    find(&app, me, q).await.map(Json)
}

/// Checks the stops and computes what is stored with them.
pub async fn make_plan(app: &App, user: Uuid, p: NewPlan) -> Result<Plan> {
    let name = clean_name(&p.name, "Nama rute", 60)?;
    let stops = p
        .stops
        .into_iter()
        .map(|s| {
            Ok(Place {
                name: clean_name(&s.name, "Nama titik", 80)?,
                ..s
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let q = RouteQuery {
        points: stops.iter().map(|s| (s.lat, s.lng)).collect(),
        live: false,
    };
    let r = find(app, user, q).await?;
    Ok(Plan {
        id: Uuid::new_v4(),
        name,
        stops,
        line: encode(&simplify(&decode(&r.line), 15.0)),
        km: r.km,
        secs: r.secs,
    })
}

async fn plans(State(app): State<App>, User(me): User) -> Result<Json<Vec<Plan>>> {
    let rows: Vec<String> =
        sqlx::query_scalar("select body from plans where user_id = $1 order by created_at desc")
            .bind(me)
            .fetch_all(&app.db)
            .await?;
    Ok(Json(
        rows.iter()
            .filter_map(|r| serde_json::from_str(r).ok())
            .collect(),
    ))
}

async fn save(
    State(app): State<App>,
    User(me): User,
    Json(p): Json<NewPlan>,
) -> Result<Json<Plan>> {
    let n: i64 = sqlx::query_scalar("select count(*) from plans where user_id = $1")
        .bind(me)
        .fetch_one(&app.db)
        .await?;
    if n >= MAX_PLANS {
        return Err(bad("Maksimal 50 rute tersimpan. Hapus yang lama dulu."));
    }
    let p = make_plan(&app, me, p).await?;
    sqlx::query("insert into plans (id, user_id, body) values ($1, $2, $3)")
        .bind(p.id)
        .bind(me)
        .bind(serde_json::to_string(&p)?)
        .execute(&app.db)
        .await?;
    Ok(Json(p))
}

async fn remove(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let r = sqlx::query("delete from plans where id = $1 and user_id = $2")
        .bind(id)
        .bind(me)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Area {
    pub s: f64,
    pub w: f64,
    pub n: f64,
    pub e: f64,
}

impl Area {
    pub fn check(&self, max: f64) -> Result<()> {
        if !valid_latlng(self.s, self.w)
            || !valid_latlng(self.n, self.e)
            || self.n - self.s > max
            || self.e - self.w > max
        {
            return Err(bad("Perbesar peta dulu"));
        }
        Ok(())
    }
}

/// A road only shows up once three different people rode it, so nobody's home
/// or habits can be read from the map. Where anyone went 100 km/h or faster
/// it shows up at once: those places are a warning to everyone.
async fn heat(
    State(app): State<App>,
    User(_): User,
    Query(a): Query<Area>,
) -> Result<Json<Vec<HeatCell>>> {
    a.check(3.0)?;
    let rows: Vec<(f64, f64, i64, i64)> = sqlx::query_as(concat!(
        "select round(p.lat / 0.001) * 0.001, round(p.lng / 0.001) * 0.001, count(distinct r.user_id),
                count(distinct r.user_id) filter (where ",
        crate::speed::FAST!(),
        ")
         from ride_points p join rides r on r.id = p.ride_id
         where p.moving and p.lat between $1 and $2 and p.lng between $3 and $4
           and r.verdict in ('verified', 'unranked')
         group by 1, 2
         having count(distinct r.user_id) >= 3 or bool_or(",
        crate::speed::FAST!(),
        ")
         order by 3 desc limit 5000"
    ))
    .bind(a.s)
    .bind(a.n)
    .bind(a.w)
    .bind(a.e)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(lat, lng, riders, speeders)| HeatCell {
                lat,
                lng,
                riders,
                speeders,
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_legs_become_one_route() {
        let shape = |p: &[(f64, f64)]| encode(p);
        let a: Answer = serde_json::from_value(json!({"trip": {"legs": [
            {"shape": shape(&[(0.0, 0.0), (0.01, 0.0), (0.01, 0.01), (0.02, 0.01)]), "maneuvers": [
                {"type": 2, "street_names": ["Jalan A"], "length": 1.1, "time": 60.0, "begin_shape_index": 0},
                {"type": 26, "street_names": ["9"], "length": 0.1, "time": 5.0, "begin_shape_index": 1, "roundabout_exit_count": 3},
                {"type": 27, "street_names": ["Jalan B"], "length": 1.0, "time": 55.0, "begin_shape_index": 1},
                {"type": 8, "street_names": ["Jalan C"], "length": 1.0, "time": 50.0, "begin_shape_index": 2},
                {"type": 5, "length": 0.0, "time": 0.0, "begin_shape_index": 3}]},
            {"shape": shape(&[(0.02, 0.01), (0.03, 0.01)]), "maneuvers": [
                {"type": 1, "street_names": ["Jalan C"], "length": 1.1, "time": 70.0, "begin_shape_index": 0},
                {"type": 4, "length": 0.0, "time": 0.0, "begin_shape_index": 1}]}
        ]}}))
        .unwrap();
        let r = convert(a);
        assert_eq!(decode(&r.line).len(), 5);
        assert_eq!(r.legs.len(), 2);
        assert!((r.km - 4.3).abs() < 1e-9 && (r.secs - 240.0).abs() < 1e-9);
        let steps: Vec<_> = r
            .steps
            .iter()
            .map(|s| (s.at, s.turn, s.street.as_deref(), s.secs))
            .collect();
        assert_eq!(
            steps,
            [
                (0, Turn::Start, Some("Jalan A"), 60.0),
                (1, Turn::Roundabout(3), Some("Jalan B"), 110.0),
                (3, Turn::Stop(0), None, 70.0),
                (4, Turn::Stop(1), None, 0.0),
            ]
        );
    }
}
