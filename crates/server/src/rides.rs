use crate::{
    App, attest,
    auth::User,
    error::{Error, Result, bad, forbidden, is_duplicate, not_found},
    now_ms,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use base64::{Engine, prelude::BASE64_STANDARD as B64};
use chrono::{DateTime, Utc};
use moto_shared::{
    api::*,
    geo::valid_latlng,
    trust::{self, Context, Sample, Verdict},
};
use rand::Rng;
use uuid::Uuid;

pub fn router() -> Router<App> {
    Router::new()
        .route("/devices/challenge", post(challenge))
        .route("/devices", get(devices).post(enroll))
        .route("/rides", get(list).post(start))
        .route("/rides/{id}", get(track).delete(remove))
        .route(
            "/rides/{id}/batches",
            post(batch).layer(DefaultBodyLimit::max(1 << 20)),
        )
        .route("/rides/{id}/finish", post(finish))
}

// ---- Devices ----

async fn challenge(State(app): State<App>, User(me): User) -> Result<Json<Challenge>> {
    let bytes: [u8; 32] = rand::rng().random();
    sqlx::query(
        "delete from challenges where user_id = $1 or created_at < now() - interval '1 hour'",
    )
    .bind(me)
    .execute(&app.db)
    .await?;
    let id =
        sqlx::query_scalar("insert into challenges (user_id, bytes) values ($1, $2) returning id")
            .bind(me)
            .bind(&bytes[..])
            .fetch_one(&app.db)
            .await?;
    Ok(Json(Challenge {
        id,
        challenge: hex::encode(bytes),
    }))
}

async fn enroll(
    State(app): State<App>,
    User(me): User,
    Json(b): Json<Enroll>,
) -> Result<Json<DeviceStatus>> {
    let bytes: Option<Vec<u8>> = sqlx::query_scalar(
        "delete from challenges where id = $1 and user_id = $2
           and created_at > now() - interval '10 minutes' returning bytes",
    )
    .bind(b.challenge_id)
    .bind(me)
    .fetch_optional(&app.db)
    .await?;
    let bytes = bytes.ok_or_else(|| bad("Permintaan kedaluwarsa, coba lagi"))?;
    let chain = b
        .chain
        .iter()
        .map(|c| B64.decode(c))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| bad("Sertifikat tidak bisa dibaca"))?;
    let a = attest::verify(&chain, &bytes, &app.policy).map_err(bad)?;
    let problem = a.problem.or_else(|| {
        attest::revoked(&a.serials, &app.revoked.read().unwrap())
            .then_some("Sertifikat keamanan HP ini sudah dicabut Google")
    });
    let model: String = b
        .model
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let id = sqlx::query_scalar(
        "insert into devices (user_id, model, public_key, trusted, problem, serials)
         values ($1,$2,$3,$4,$5,$6) returning id",
    )
    .bind(me)
    .bind(&model)
    .bind(&a.public_key)
    .bind(problem.is_none())
    .bind(problem)
    .bind(&a.serials)
    .fetch_one(&app.db)
    .await?;
    tracing::info!(%id, %model, ?problem, "device enrolled");
    Ok(Json(DeviceStatus {
        id,
        model,
        trusted: problem.is_none(),
        problem: problem.map(Into::into),
    }))
}

async fn devices(State(app): State<App>, User(me): User) -> Result<Json<Vec<DeviceStatus>>> {
    let rows: Vec<(Uuid, String, bool, Option<String>)> = sqlx::query_as(
        "select id, model, trusted, problem from devices where user_id = $1 order by created_at desc limit 10",
    )
    .bind(me)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, model, trusted, problem)| DeviceStatus {
                id,
                model,
                trusted,
                problem,
            })
            .collect(),
    ))
}

pub struct Device {
    pub key: Vec<u8>,
    pub trusted: bool,
}

pub async fn device(app: &App, user: Uuid, id: Uuid) -> sqlx::Result<Option<Device>> {
    let row: Option<(Vec<u8>, bool, Vec<String>)> = sqlx::query_as(
        "select public_key, trusted, serials from devices where id = $1 and user_id = $2",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.map(|(key, trusted, serials)| Device {
        key,
        // Certificates can be revoked after enrolment.
        trusted: trusted && !attest::revoked(&serials, &app.revoked.read().unwrap()),
    }))
}

// ---- Recording ----

async fn start(
    State(app): State<App>,
    User(me): User,
    Json(b): Json<StartRide>,
) -> Result<Json<RideStarted>> {
    if let Some(d) = b.device
        && device(&app, me, d).await?.is_none()
    {
        // 410 tells the phone to enrol again.
        return Err(Error::Client(
            StatusCode::GONE,
            "Perangkat belum terdaftar".into(),
        ));
    }
    // A ride left open (dead battery, crash) is settled with what arrived.
    let open: Option<Uuid> =
        sqlx::query_scalar("select id from rides where user_id = $1 and finished_at is null")
            .bind(me)
            .fetch_optional(&app.db)
            .await?;
    if let Some(id) = open {
        settle(&app, me, id, None).await?;
    }
    let seed = hex::encode(rand::rng().random::<[u8; 32]>());
    let id = sqlx::query_scalar(
        "insert into rides (user_id, device_id, seed, bike_id)
         values ($1, $2, $3, (select id from bikes where user_id = $1 and (id = $4 or ($4 is null and main))))
         returning id",
    )
    .bind(me)
    .bind(b.device)
    .bind(&seed)
    .bind(b.bike)
    .fetch_one(&app.db)
    .await
    .map_err(|e| if is_duplicate(&e) { bad("Ride lain masih berjalan") } else { e.into() })?;
    Ok(Json(RideStarted { id, seed }))
}

/// Batches form a hash chain starting at a server-chosen seed, and each one is
/// signed by the phone's hardware key. Nothing can be inserted, dropped or
/// edited afterwards without it showing.
async fn batch(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    h: HeaderMap,
    body: Bytes,
) -> Result<StatusCode> {
    let ride: Option<(Option<Uuid>, String)> = sqlx::query_as(
        "select device_id, seed from rides where id = $1 and user_id = $2 and finished_at is null",
    )
    .bind(id)
    .bind(me)
    .fetch_optional(&app.db)
    .await?;
    let (device_id, seed) = ride.ok_or_else(not_found)?;
    if let Some(d) = device_id {
        let dev = device(&app, me, d).await?.ok_or_else(forbidden)?;
        let sig = h
            .get("x-moto-sig")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| B64.decode(s).ok())
            .ok_or_else(|| bad("Tanda tangan tidak ada"))?;
        if !attest::verify_signature(&dev.key, &body, &sig) {
            return Err(bad("Tanda tangan tidak cocok"));
        }
    }
    let b: RideBatch = serde_json::from_slice(&body).map_err(|_| bad("Format data salah"))?;
    if b.ride != id || b.samples.is_empty() || b.samples.len() > 2000 {
        return Err(bad("Format data salah"));
    }
    let hash = attest::sha256_hex(&body);
    let last: Option<(i32, String)> = sqlx::query_as(
        "select seq, hash from ride_batches where ride_id = $1 order by seq desc limit 1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let (next, prev) = match last {
        // The phone never saw our answer and sent it again.
        Some((seq, h)) if seq == b.seq && h == hash => return Ok(StatusCode::NO_CONTENT),
        Some((seq, h)) => (seq + 1, h),
        None => (0, seed),
    };
    if b.seq != next || b.prev != prev {
        return Err(Error::Client(
            StatusCode::CONFLICT,
            "Urutan data tidak cocok".into(),
        ));
    }
    if next > 10_000 {
        return Err(bad("Ride terlalu panjang"));
    }
    sqlx::query(
        "insert into ride_batches (ride_id, seq, prev, hash, body) values ($1,$2,$3,$4,$5)
         on conflict do nothing",
    )
    .bind(id)
    .bind(b.seq)
    .bind(b.prev)
    .bind(hash)
    .bind(&body[..])
    .execute(&app.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn finish(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<FinishRide>,
) -> Result<Json<Ride>> {
    settle(&app, me, id, Some(b.batches)).await?;
    Ok(Json(load_ride(&app, me, id).await?))
}

#[derive(sqlx::FromRow)]
struct OpenRide {
    started_at: DateTime<Utc>,
    device_id: Option<Uuid>,
    finished_at: Option<DateTime<Utc>>,
    bike_id: Option<Uuid>,
}

async fn settle(app: &App, me: Uuid, id: Uuid, expected: Option<i32>) -> Result<()> {
    let mut tx = app.db.begin().await?;
    let ride: OpenRide = sqlx::query_as(
        "select started_at, device_id, finished_at, bike_id from rides where id = $1 and user_id = $2 for update",
    )
    .bind(id)
    .bind(me)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(not_found)?;
    if ride.finished_at.is_some() {
        return Ok(());
    }
    let bodies: Vec<Vec<u8>> =
        sqlx::query_scalar("select body from ride_batches where ride_id = $1 order by seq")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    let mut samples: Vec<Sample> = vec![];
    for b in &bodies {
        samples.extend(serde_json::from_slice::<RideBatch>(b)?.samples);
    }

    let valid: Vec<(usize, &Sample)> = samples
        .iter()
        .enumerate()
        .filter(|(_, s)| valid_latlng(s.lat, s.lng))
        .collect();
    sqlx::query(
        "insert into ride_points (ride_id, i, lat, lng, moving, kmh, at)
         select $1, i, lat, lng, moving, kmh, to_timestamp(t / 1000.0)
         from unnest($2::int[], $3::float8[], $4::float8[], $5::bool[], $6::real[], $7::int8[])
           as x(i, lat, lng, moving, kmh, t)",
    )
    .bind(id)
    .bind(valid.iter().map(|(i, _)| *i as i32).collect::<Vec<_>>())
    .bind(valid.iter().map(|(_, s)| s.lat).collect::<Vec<_>>())
    .bind(valid.iter().map(|(_, s)| s.lng).collect::<Vec<_>>())
    .bind(valid.iter().map(|(_, s)| s.spd > 1.5).collect::<Vec<_>>())
    .bind(valid.iter().map(|(_, s)| s.spd * 3.6).collect::<Vec<_>>())
    .bind(valid.iter().map(|(_, s)| s.t).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    // Receiver noise makes exact repeats practically impossible in real life.
    let replay: f64 = sqlx::query_scalar(
        "select coalesce(avg((exists (
             select 1 from ride_points o where o.moving and o.lat = p.lat and o.lng = p.lng and o.ride_id <> $1
           ))::int), 0)::float8
         from ride_points p where p.ride_id = $1 and p.moving",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;

    let trusted = match ride.device_id {
        Some(d) => device(app, me, d).await?.is_some_and(|d| d.trusted),
        None => false,
    };
    let start_ms = ride.started_at.timestamp_millis();
    let r = trust::evaluate(
        &samples,
        Context {
            server_start_ms: start_ms,
            server_elapsed_ms: now_ms() - start_ms,
            device_trusted: trusted,
            chain_intact: expected.is_none_or(|n| n as usize == bodies.len()),
            replay_ratio: replay as f32,
        },
    );
    sqlx::query(
        "update rides set finished_at = now(), distance_m=$2, duration_ms=$3, moving_ms=$4,
           max_speed_kmh=$5, avg_speed_kmh=$6, verdict=$7, reasons=$8 where id = $1",
    )
    .bind(id)
    .bind(r.distance_m)
    .bind(r.duration_ms)
    .bind(r.moving_ms)
    .bind(r.max_speed_kmh)
    .bind(r.avg_speed_kmh)
    .bind(r.verdict.as_str())
    .bind(serde_json::to_string(&r.reasons)?)
    .execute(&mut *tx)
    .await?;
    if matches!(r.verdict, Verdict::Verified | Verdict::Unranked) {
        sqlx::query(
            "update bikes set odometer_km = odometer_km + round($2 / 1000)::int where id = $1",
        )
        .bind(ride.bike_id)
        .bind(r.distance_m)
        .execute(&mut *tx)
        .await?;
        // Raw sensor data is only needed to investigate doubtful rides.
        sqlx::query("delete from ride_batches where ride_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    tracing::info!(ride = %id, verdict = r.verdict.as_str(), reasons = ?r.reasons, km = r.distance_m / 1000.0, "ride settled");
    Ok(())
}

// ---- History ----

#[derive(sqlx::FromRow)]
struct RideRow {
    id: Uuid,
    started_at: DateTime<Utc>,
    finished: bool,
    distance_m: f64,
    duration_ms: i64,
    moving_ms: i64,
    avg_speed_kmh: f32,
    max_speed_kmh: f32,
    bike: Option<String>,
    brand: Option<String>,
    verdict: String,
    reasons: String,
}

impl From<RideRow> for Ride {
    fn from(r: RideRow) -> Self {
        Ride {
            id: r.id,
            started_at: r.started_at.timestamp_millis(),
            finished: r.finished,
            distance_km: r.distance_m / 1000.0,
            duration_ms: r.duration_ms,
            moving_ms: r.moving_ms,
            avg_speed_kmh: r.avg_speed_kmh,
            max_speed_kmh: r.max_speed_kmh,
            bike: r.bike,
            bike_brand: r.brand,
            verdict: Verdict::parse(&r.verdict),
            reasons: serde_json::from_str(&r.reasons).unwrap_or_default(),
        }
    }
}

async fn rides(app: &App, me: Uuid, only: Option<Uuid>) -> Result<Vec<Ride>> {
    let rows: Vec<RideRow> = sqlx::query_as(
        "select r.id, r.started_at, r.finished_at is not null as finished, r.distance_m, r.duration_ms,
                r.moving_ms, r.avg_speed_kmh, r.max_speed_kmh, b.model as bike, b.brand, r.verdict, r.reasons
         from rides r left join bikes b on b.id = r.bike_id
         where r.user_id = $1 and ($2::uuid is null or r.id = $2)
         order by r.started_at desc limit 200",
    )
    .bind(me)
    .bind(only)
    .fetch_all(&app.db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

async fn load_ride(app: &App, me: Uuid, id: Uuid) -> Result<Ride> {
    rides(app, me, Some(id)).await?.pop().ok_or_else(not_found)
}

async fn list(State(app): State<App>, User(me): User) -> Result<Json<Vec<Ride>>> {
    Ok(Json(rides(&app, me, None).await?))
}

async fn track(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<Json<RideTrack>> {
    let ride = load_ride(&app, me, id).await?;
    let pts: Vec<(f64, f64)> =
        sqlx::query_as("select lng, lat from ride_points where ride_id = $1 order by i")
            .bind(id)
            .fetch_all(&app.db)
            .await?;
    // Enough for a smooth line on a phone screen.
    let step = pts.len().div_ceil(3000).max(1);
    let last = pts.len().saturating_sub(1);
    let line = pts
        .iter()
        .enumerate()
        .filter(|(i, _)| i % step == 0 || *i == last)
        .map(|(_, p)| [p.0, p.1])
        .collect();
    Ok(Json(RideTrack { ride, line }))
}

async fn remove(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    sqlx::query("delete from rides where id = $1 and user_id = $2 and finished_at is not null")
        .bind(id)
        .bind(me)
        .execute(&app.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
