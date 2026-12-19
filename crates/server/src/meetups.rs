//! A group's next ride: where and when to meet, who comes, who is there. And
//! the day's ride log: arrivals, and riders whose phone went quiet.

use crate::{
    App,
    auth::{User, clean_name},
    error::{Result, bad, not_found},
    groups::{require_member, system_message},
    now_ms,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use chrono::{DateTime, Utc};
use moto_shared::{
    api::*,
    geo::{distance_m, valid_latlng},
    ws::{LivePos, RiderPos, ServerMsg},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::Duration,
};
use uuid::Uuid;

const HOUR: i64 = 3_600_000;
/// Close enough to the meeting point to count as there, plus GPS accuracy.
const THERE_M: f64 = 80.0;
/// Arrivals count from a while before the meeting time until after it.
const EARLY: i64 = 3 * HOUR;
const LATE: i64 = 2 * HOUR;
/// How far back the ride log of "today" reaches.
const TODAY: i64 = 18 * HOUR;

pub fn router() -> Router<App> {
    Router::new()
        .route("/groups/{id}/meetup", put(set).delete(clear))
        .route("/groups/{id}/meetup/answer", put(answer))
        .route("/groups/{id}/today", get(today))
}

/// Meeting points kept in memory, so every live position can be checked.
#[derive(Default)]
pub struct Meetups(Mutex<Spots>);

#[derive(Default)]
struct Spots {
    /// group -> (meetup, place, unix ms)
    by_group: HashMap<Uuid, (Uuid, (f64, f64), i64)>,
    /// (meetup, user) already noticed there.
    arrived: HashSet<(Uuid, Uuid)>,
}

impl Meetups {
    fn lock(&self) -> std::sync::MutexGuard<'_, Spots> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    group_id: Uuid,
    place_name: String,
    lat: f64,
    lng: f64,
    meet_at: DateTime<Utc>,
    created_by: Option<Uuid>,
}

async fn refresh(app: &App, group: Option<Uuid>) -> Result<()> {
    let rows: Vec<Row> = sqlx::query_as(
        "select id, group_id, place_name, lat, lng, meet_at, created_by from meetups
         where $1::uuid is null or group_id = $1",
    )
    .bind(group)
    .fetch_all(&app.db)
    .await?;
    let there: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "select a.meetup_id, a.user_id from meetup_answers a join meetups m on m.id = a.meetup_id
         where a.arrived_at is not null and ($1::uuid is null or m.group_id = $1)",
    )
    .bind(group)
    .fetch_all(&app.db)
    .await?;
    let mut s = app.meetups.lock();
    match group {
        Some(g) => {
            s.by_group.remove(&g);
        }
        None => s.by_group.clear(),
    }
    for r in rows {
        s.by_group.insert(
            r.group_id,
            (r.id, (r.lat, r.lng), r.meet_at.timestamp_millis()),
        );
    }
    s.arrived.extend(there);
    Ok(())
}

/// Loads every meeting point at startup.
pub async fn load_all(app: &App) -> anyhow::Result<()> {
    refresh(app, None)
        .await
        .map_err(|e| anyhow::anyhow!("{e:?}"))
}

/// Meetup, rider, answer, arrival.
type AnswerRow = (Uuid, Uuid, Option<String>, Option<DateTime<Utc>>);

/// The meetups of these groups, with everyone's answers.
pub async fn load(app: &App, groups: &[Uuid]) -> Result<HashMap<Uuid, Meetup>> {
    let rows: Vec<Row> = sqlx::query_as(
        "select id, group_id, place_name, lat, lng, meet_at, created_by from meetups
         where group_id = any($1)",
    )
    .bind(groups)
    .fetch_all(&app.db)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let answers: Vec<AnswerRow> = sqlx::query_as(
        "select meetup_id, user_id, answer, arrived_at from meetup_answers where meetup_id = any($1)",
    )
    .bind(&ids)
    .fetch_all(&app.db)
    .await?;
    let mut by: HashMap<Uuid, Vec<MeetupAnswer>> = HashMap::new();
    for (m, user, answer, arrived) in answers {
        by.entry(m).or_default().push(MeetupAnswer {
            user,
            answer: Answer::parse(answer.as_deref()),
            arrived: arrived.map(|t| t.timestamp_millis()),
        });
    }
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.group_id,
                Meetup {
                    answers: by.remove(&r.id).unwrap_or_default(),
                    id: r.id,
                    spec: MeetupSpec {
                        place: Place {
                            name: r.place_name,
                            lat: r.lat,
                            lng: r.lng,
                        },
                        at: r.meet_at.timestamp_millis(),
                    },
                    by: r.created_by,
                },
            )
        })
        .collect())
}

fn changed(app: &App, group: Uuid) {
    app.hub
        .send_group(group, &ServerMsg::GroupChanged { group });
}

/// Any member may set the meeting point; a new one starts the answers over.
async fn set(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<MeetupSpec>,
) -> Result<StatusCode> {
    require_member(&app, id, me)?;
    if !valid_latlng(b.place.lat, b.place.lng) {
        return Err(bad("Lokasi tidak valid"));
    }
    let name = clean_name(&b.place.name, "Nama titik kumpul", 80)?;
    let now = now_ms();
    if b.at < now - HOUR || b.at > now + 60 * 24 * HOUR {
        return Err(bad("Waktu kumpul paling lambat 60 hari lagi"));
    }
    let at = DateTime::from_timestamp_millis(b.at).ok_or_else(|| bad("Waktu tidak valid"))?;
    let mut tx = app.db.begin().await?;
    sqlx::query("delete from meetups where group_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let meetup: Uuid = sqlx::query_scalar(
        "insert into meetups (group_id, place_name, lat, lng, meet_at, created_by)
         values ($1,$2,$3,$4,$5,$6) returning id",
    )
    .bind(id)
    .bind(&name)
    .bind(b.place.lat)
    .bind(b.place.lng)
    .bind(at)
    .bind(me)
    .fetch_one(&mut *tx)
    .await?;
    // Whoever sets it comes.
    sqlx::query("insert into meetup_answers (meetup_id, user_id, answer) values ($1, $2, 'yes')")
        .bind(meetup)
        .bind(me)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    refresh(&app, Some(id)).await?;
    system_message(&app, id, me, &format!("mengatur titik kumpul: {name}")).await?;
    changed(&app, id);
    Ok(StatusCode::NO_CONTENT)
}

async fn clear(State(app): State<App>, User(me): User, Path(id): Path<Uuid>) -> Result<StatusCode> {
    require_member(&app, id, me)?;
    let n = sqlx::query("delete from meetups where group_id = $1")
        .bind(id)
        .execute(&app.db)
        .await?;
    if n.rows_affected() > 0 {
        refresh(&app, Some(id)).await?;
        system_message(&app, id, me, "menghapus titik kumpul").await?;
        changed(&app, id);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn answer(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<AnswerBody>,
) -> Result<StatusCode> {
    require_member(&app, id, me)?;
    let n = sqlx::query(
        "insert into meetup_answers (meetup_id, user_id, answer)
         select id, $2, $3 from meetups where group_id = $1
         on conflict (meetup_id, user_id) do update set answer = excluded.answer",
    )
    .bind(id)
    .bind(me)
    .bind(b.answer.as_str())
    .execute(&app.db)
    .await?;
    if n.rows_affected() == 0 {
        return Err(not_found());
    }
    changed(&app, id);
    Ok(StatusCode::NO_CONTENT)
}

// ---- Arrivals ----

/// Meeting points `user` just reached, given a live position: group and meetup.
fn reached(app: &App, user: Uuid, p: &LivePos, now: i64) -> Vec<(Uuid, Uuid)> {
    let groups = app.hub.seen_by(user);
    let mut s = app.meetups.lock();
    let mut out = vec![];
    for g in groups {
        let Some(&(meetup, place, at)) = s.by_group.get(&g) else {
            continue;
        };
        let near = THERE_M + (p.accuracy as f64).min(50.0);
        if !(at - EARLY..=at + LATE).contains(&now) || distance_m(place, (p.lat, p.lng)) > near {
            continue;
        }
        if s.arrived.insert((meetup, user)) {
            out.push((g, meetup));
        }
    }
    out
}

/// Called with every accepted live position.
pub fn check(app: &App, user: Uuid, p: &LivePos) {
    let now = now_ms();
    let hits = reached(app, user, p, now);
    if hits.is_empty() {
        return;
    }
    let app = app.clone();
    tokio::spawn(async move {
        for (group, meetup) in hits {
            let r = async {
                sqlx::query(
                    "insert into meetup_answers (meetup_id, user_id, answer, arrived_at)
                     values ($1, $2, 'yes', now())
                     on conflict (meetup_id, user_id)
                     do update set arrived_at = now(), answer = coalesce(meetup_answers.answer, 'yes')",
                )
                .bind(meetup)
                .bind(user)
                .execute(&app.db)
                .await?;
                log(&app, group, user, RideLogKind::Arrived, None).await?;
                system_message(&app, group, user, "sudah sampai di titik kumpul").await?;
                changed(&app, group);
                Result::Ok(())
            }
            .await;
            if let Err(e) = r {
                tracing::warn!("arrival: {e:?}");
            }
        }
    });
}

// ---- Ride log ----

/// Writes an entry and tells the group.
async fn log(
    app: &App,
    group: Uuid,
    user: Uuid,
    kind: RideLogKind,
    last: Option<&RiderPos>,
) -> Result<()> {
    let entry: RideLogEntry = sqlx::query_as::<_, LogRow>(
        "with l as (
           insert into ride_log (group_id, user_id, kind, battery, lat, lng)
           values ($1,$2,$3,$4,$5,$6) returning *)
         select l.id, l.user_id, u.name, l.kind, l.battery, l.lat, l.lng, l.at
         from l join users u on u.id = l.user_id",
    )
    .bind(group)
    .bind(user)
    .bind(kind.as_str())
    .bind(last.and_then(|p| p.pos.battery).map(i16::from))
    .bind(last.map(|p| p.pos.lat))
    .bind(last.map(|p| p.pos.lng))
    .fetch_one(&app.db)
    .await?
    .into();
    app.hub
        .send_group(group, &ServerMsg::RideLog { group, entry });
    Ok(())
}

#[derive(sqlx::FromRow)]
struct LogRow {
    id: i64,
    user_id: Uuid,
    name: String,
    kind: String,
    battery: Option<i16>,
    lat: Option<f64>,
    lng: Option<f64>,
    at: DateTime<Utc>,
}

impl From<LogRow> for RideLogEntry {
    fn from(r: LogRow) -> Self {
        Self {
            id: r.id,
            user: r.user_id,
            name: r.name,
            kind: RideLogKind::parse(&r.kind),
            battery: r.battery.and_then(|b| u8::try_from(b).ok()),
            lat: r.lat,
            lng: r.lng,
            at: r.at.timestamp_millis(),
        }
    }
}

/// Today's ride log of a group, newest first.
async fn today(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<RideLogEntry>>> {
    require_member(&app, id, me)?;
    let rows: Vec<LogRow> = sqlx::query_as(
        "select l.id, l.user_id, u.name, l.kind, l.battery, l.lat, l.lng, l.at
         from ride_log l join users u on u.id = l.user_id
         where l.group_id = $1 and l.at > $2
         order by l.at desc, l.id desc limit 100",
    )
    .bind(id)
    .bind(DateTime::from_timestamp_millis(now_ms() - TODAY).expect("valid"))
    .fetch_all(&app.db)
    .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// A lost rider's phone spoke again.
pub fn back(app: &App, user: Uuid) {
    let app = app.clone();
    tokio::spawn(async move {
        for g in app.hub.seen_by(user) {
            if let Err(e) = log(&app, g, user, RideLogKind::Back, None).await {
                tracing::warn!("ride log: {e:?}");
            }
        }
    });
}

/// Runs for the life of the server: greys out and then removes riding phones
/// that went quiet, and notes it in the ride log of their groups.
pub async fn watch_riders(app: App) {
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        tick.tick().await;
        for last in app.hub.watch(now_ms()) {
            for g in app.hub.seen_by(last.user) {
                if let Err(e) = log(&app, g, last.user, RideLogKind::Lost, Some(&last)).await {
                    tracing::warn!("ride log: {e:?}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrival_window_and_distance() {
        // The time window and distance rule, without a database.
        let place = (-6.6, 106.8);
        let at = 10 * HOUR;
        let near = (-6.6005, 106.8);
        assert!(distance_m(place, near) < THERE_M);
        assert!((at - EARLY..=at + LATE).contains(&(at - HOUR)));
        assert!(!(at - EARLY..=at + LATE).contains(&(at + 3 * HOUR)));
    }
}
