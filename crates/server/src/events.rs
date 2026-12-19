//! Rides, meetups and road news on the map, for one group or everyone nearby.

use crate::{
    App,
    auth::{User, clean_name},
    error::{Result, bad, forbidden, not_found},
    garage::check_jpeg,
    groups::{require_member, system_message},
    now_ms,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post, put},
};
use chrono::{DateTime, Utc};
use moto_shared::{
    api::{Badge, Event, EventKind, EventSpec, Going, InfoTag, Place},
    geo::valid_latlng,
};
use serde::Deserialize;
use uuid::Uuid;

pub fn router() -> Router<App> {
    Router::new()
        .route("/events", get(list).post(create))
        .route("/events/{id}", get(one).delete(remove))
        .route("/events/{id}/going", put(going))
        .route("/events/{id}/report", post(report))
        .route("/events/{id}/poster", post(set_poster))
        .route("/posters/{id}", get(poster))
}

const HOUR: i64 = 3_600_000;
/// Open public events per rider, so nobody floods the map. Brands run more.
const MAX_PUBLIC: i64 = 5;
const MAX_PUBLIC_OFFICIAL: i64 = 30;
/// Highest price anyone can mean, Rupiah.
const MAX_PRICE: i64 = 100_000_000;
/// Reports from different riders that take a public event down.
const REPORTS: i64 = 3;

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    kind: String,
    title: String,
    note: Option<String>,
    place_name: String,
    lat: f64,
    lng: f64,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
    price: Option<i64>,
    booking: Option<String>,
    tag: Option<String>,
    poster: Option<Uuid>,
    by_badge: Option<String>,
    group_id: Option<Uuid>,
    group_name: Option<String>,
    user_id: Uuid,
    by_name: String,
    by_avatar: Option<Uuid>,
    going: i64,
    me_going: bool,
    mine: bool,
}

fn kind_str(k: EventKind) -> &'static str {
    match k {
        EventKind::Ride => "ride",
        EventKind::Meet => "meet",
        EventKind::Info => "info",
    }
}

impl From<Row> for Event {
    fn from(r: Row) -> Self {
        Event {
            id: r.id,
            spec: EventSpec {
                kind: match r.kind.as_str() {
                    "ride" => EventKind::Ride,
                    "meet" => EventKind::Meet,
                    _ => EventKind::Info,
                },
                title: r.title,
                note: r.note,
                place: Place {
                    name: r.place_name,
                    lat: r.lat,
                    lng: r.lng,
                },
                starts_at: r.starts_at.timestamp_millis(),
                ends_at: r.ends_at.timestamp_millis(),
                group: r.group_id,
                price: r.price,
                booking: r.booking,
                tag: InfoTag::parse(r.tag.as_deref()),
            },
            group_name: r.group_name,
            by: r.user_id,
            by_name: r.by_name,
            by_avatar: r.by_avatar,
            by_badge: Badge::parse(r.by_badge.as_deref()),
            poster: r.poster,
            going: r.going,
            me_going: r.me_going,
            mine: r.mine,
        }
    }
}

/// Events I can see that are not over yet. Public ones only inside the area,
/// unless one id is asked for; those of my groups wherever they are. Reports
/// do not take down what a checked account posts.
async fn load(app: &App, me: Uuid, only: Option<Uuid>, area: Option<&Area>) -> Result<Vec<Event>> {
    let a = area.map_or([0.0; 4], |a| [a.s, a.n, a.w, a.e]);
    let rows: Vec<Row> = sqlx::query_as(
        "select e.id, e.kind, e.title, e.note, e.place_name, e.lat, e.lng, e.starts_at, e.ends_at,
                e.price, e.booking, e.tag, ps.id as poster, u.badge as by_badge,
                e.group_id, g.name as group_name, e.user_id, u.name as by_name, av.id as by_avatar,
                (select count(*) from event_going x where x.event_id = e.id) as going,
                exists(select 1 from event_going x where x.event_id = e.id and x.user_id = $1) as me_going,
                (e.user_id = $1 or g.owner_id is not distinct from $1) as mine
         from events e
         join users u on u.id = e.user_id
         left join groups g on g.id = e.group_id
         left join avatars av on av.user_id = e.user_id
         left join event_posters ps on ps.event_id = e.id
         where e.ends_at > now()
           and ($2::uuid is null or e.id = $2)
           and case when e.group_id is null then
                 (e.user_id = $1 or u.badge is not null or (select count(*) from event_reports r where r.event_id = e.id) < $7)
                 and ($2::uuid is not null or (e.lat between $3 and $4 and e.lng between $5 and $6))
               else exists(select 1 from members m where m.group_id = e.group_id and m.user_id = $1) end
         order by e.starts_at, e.id limit 300",
    )
    .bind(me)
    .bind(only)
    .bind(a[0])
    .bind(a[1])
    .bind(a[2])
    .bind(a[3])
    .bind(REPORTS)
    .fetch_all(&app.db)
    .await?;
    Ok(rows.into_iter().map(Event::from).collect())
}

/// Roads reported closed, jammed or flooded right now, inside a box. Live
/// routes go around them. Taken-down reports do not count.
pub async fn avoid_spots(app: &App, s: f64, w: f64, n: f64, e: f64) -> Result<Vec<(f64, f64)>> {
    Ok(sqlx::query_as(
        "select e.lat, e.lng from events e join users u on u.id = e.user_id
         where e.kind = 'info' and e.tag in ('macet', 'tutup', 'banjir')
           and e.starts_at <= now() and e.ends_at > now()
           and e.lat between $1 and $3 and e.lng between $2 and $4
           and (u.badge is not null or (select count(*) from event_reports r where r.event_id = e.id) < $5)
         limit 50",
    )
    .bind(s)
    .bind(w)
    .bind(n)
    .bind(e)
    .bind(REPORTS)
    .fetch_all(&app.db)
    .await?)
}

async fn load_one(app: &App, me: Uuid, id: Uuid) -> Result<Event> {
    load(app, me, Some(id), None)
        .await?
        .pop()
        .ok_or_else(not_found)
}

#[derive(Deserialize)]
struct Area {
    s: f64,
    w: f64,
    n: f64,
    e: f64,
}

async fn list(
    State(app): State<App>,
    User(me): User,
    Query(a): Query<Area>,
) -> Result<Json<Vec<Event>>> {
    if !valid_latlng(a.s, a.w) || !valid_latlng(a.n, a.e) || a.n - a.s > 6.0 || a.e - a.w > 6.0 {
        return Err(bad("Perbesar peta dulu"));
    }
    Ok(Json(load(&app, me, None, Some(&a)).await?))
}

async fn one(State(app): State<App>, User(me): User, Path(id): Path<Uuid>) -> Result<Json<Event>> {
    Ok(Json(load_one(&app, me, id).await?))
}

fn optional(s: Option<String>, max: usize) -> Result<Option<String>> {
    let Some(s) = s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if s.chars().count() > max {
        return Err(bad(format!("Keterangan maksimal {max} karakter")));
    }
    Ok(Some(
        s.chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect(),
    ))
}

/// A link that starts with https, or a phone number, kept as the digits
/// WhatsApp wants: 08xx becomes 628xx.
fn booking(s: Option<String>) -> Result<Option<String>> {
    let Some(s) = s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let wrong = || bad("Reservasi diisi link https:// atau nomor WhatsApp");
    if s.len() > 300 || s.chars().any(|c| c.is_control()) {
        return Err(wrong());
    }
    if let Some(rest) = s.strip_prefix("https://") {
        if rest.len() < 4 || !rest.contains('.') || s.chars().any(char::is_whitespace) {
            return Err(wrong());
        }
        return Ok(Some(s));
    }
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if !s
        .chars()
        .all(|c| c.is_ascii_digit() || " +-().".contains(c))
        || !(9..=15).contains(&digits.len())
    {
        return Err(wrong());
    }
    Ok(Some(match digits.strip_prefix('0') {
        Some(rest) => format!("62{rest}"),
        None => digits,
    }))
}

fn time(ms: i64) -> Result<DateTime<Utc>> {
    DateTime::from_timestamp_millis(ms).ok_or_else(|| bad("Waktu tidak valid"))
}

async fn create(
    State(app): State<App>,
    User(me): User,
    Json(b): Json<EventSpec>,
) -> Result<Json<Event>> {
    let title = clean_name(&b.title, "Judul", 60)?;
    let note = optional(b.note, 500)?;
    let place = clean_name(&b.place.name, "Nama tempat", 80)?;
    // Checked accounts: brands, clubs, dealers and the app's makers.
    let official: bool = sqlx::query_scalar("select badge is not null from users where id = $1")
        .bind(me)
        .fetch_one(&app.db)
        .await?;
    let booking = booking(b.booking)?;
    if booking.is_some() && !official {
        return Err(bad("Link reservasi khusus akun resmi"));
    }
    if b.price.is_some_and(|p| !(0..=MAX_PRICE).contains(&p)) {
        return Err(bad("Biaya tidak valid"));
    }
    if b.kind == EventKind::Info && (b.price.is_some() || booking.is_some()) {
        return Err(bad("Info jalan tidak punya biaya atau reservasi"));
    }
    let tag = b.tag.filter(|_| b.kind == EventKind::Info);
    if !valid_latlng(b.place.lat, b.place.lng) {
        return Err(bad("Lokasi tidak valid"));
    }
    let now = now_ms();
    if b.ends_at <= b.starts_at {
        return Err(bad("Selesainya harus setelah mulai"));
    }
    if b.ends_at <= now {
        return Err(bad("Waktunya sudah lewat"));
    }
    if b.starts_at > now + 60 * 24 * HOUR || b.starts_at < now - 24 * HOUR {
        return Err(bad("Mulainya paling lambat 60 hari lagi"));
    }
    if b.ends_at - b.starts_at > b.kind.max_hours(official) * HOUR {
        return Err(bad(match b.kind {
            EventKind::Info => "Info jalan paling lama 12 jam",
            _ if official => "Acara paling lama 14 hari",
            _ => "Acara paling lama 3 hari",
        }));
    }
    match b.group {
        Some(g) => require_member(&app, g, me)?,
        None => {
            let open: i64 = sqlx::query_scalar(
                "select count(*) from events where user_id = $1 and group_id is null and ends_at > now()",
            )
            .bind(me)
            .fetch_one(&app.db)
            .await?;
            let max = if official {
                MAX_PUBLIC_OFFICIAL
            } else {
                MAX_PUBLIC
            };
            if open >= max {
                return Err(bad(format!(
                    "Maksimal {max} acara publik yang masih berjalan"
                )));
            }
        }
    }
    let id: Uuid = sqlx::query_scalar(
        "insert into events (user_id, group_id, kind, title, note, place_name, lat, lng, starts_at, ends_at, price, booking, tag)
         values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) returning id",
    )
    .bind(me)
    .bind(b.group)
    .bind(kind_str(b.kind))
    .bind(&title)
    .bind(note)
    .bind(place)
    .bind(b.place.lat)
    .bind(b.place.lng)
    .bind(time(b.starts_at)?)
    .bind(time(b.ends_at)?)
    .bind(b.price)
    .bind(booking)
    .bind(tag.map(InfoTag::as_str))
    .fetch_one(&app.db)
    .await?;
    // Whoever makes a ride or meetup goes. Road news collects thanks from others.
    if b.kind != EventKind::Info {
        sqlx::query("insert into event_going (event_id, user_id) values ($1, $2)")
            .bind(id)
            .bind(me)
            .execute(&app.db)
            .await?;
    }
    if let Some(g) = b.group {
        let what = match b.kind {
            EventKind::Info => "membagikan info jalan",
            _ => "membuat acara",
        };
        system_message(&app, g, me, &format!("{what}: {title}")).await?;
    }
    Ok(Json(load_one(&app, me, id).await?))
}

async fn remove(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let e = load_one(&app, me, id).await?;
    if !e.mine {
        return Err(forbidden());
    }
    sqlx::query("delete from events where id = $1")
        .bind(id)
        .execute(&app.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn going(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<Going>,
) -> Result<Json<Event>> {
    let e = load_one(&app, me, id).await?;
    if e.spec.kind == EventKind::Info && e.by == me {
        return Err(bad("Terima kasih untuk info sendiri tidak dihitung"));
    }
    let q = if b.going {
        "insert into event_going (event_id, user_id) values ($1, $2) on conflict do nothing"
    } else {
        "delete from event_going where event_id = $1 and user_id = $2"
    };
    sqlx::query(q).bind(id).bind(me).execute(&app.db).await?;
    Ok(Json(load_one(&app, me, id).await?))
}

/// Only public events can be reported; a group handles its own.
async fn report(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let e = load_one(&app, me, id).await?;
    if e.spec.group.is_some() || e.by == me {
        return Err(bad("Acara ini tidak bisa dilaporkan"));
    }
    sqlx::query(
        "insert into event_reports (event_id, user_id) values ($1, $2) on conflict do nothing",
    )
    .bind(id)
    .bind(me)
    .execute(&app.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Only whoever made the event sets its poster.
async fn set_poster(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    jpeg: Bytes,
) -> Result<Json<Event>> {
    check_jpeg(&jpeg)?;
    let e = load_one(&app, me, id).await?;
    if e.by != me {
        return Err(forbidden());
    }
    sqlx::query(
        "insert into event_posters (event_id, jpeg) values ($1, $2)
         on conflict (event_id) do update set id = gen_random_uuid(), jpeg = $2",
    )
    .bind(id)
    .bind(&jpeg[..])
    .execute(&app.db)
    .await?;
    Ok(Json(load_one(&app, me, id).await?))
}

/// Like bike photos: image tags cannot send a token, the random id is the key.
async fn poster(State(app): State<App>, Path(id): Path<Uuid>) -> Result<impl IntoResponse> {
    let jpeg: Vec<u8> = sqlx::query_scalar("select jpeg from event_posters where id = $1")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(not_found)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
        ],
        jpeg,
    ))
}
