use crate::{
    App,
    auth::{User, clean_name},
    error::{Result, bad, not_found},
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{delete, get, post, put},
};
use chrono::NaiveDate;
use moto_shared::api::{Bike, BikeSpec, LogEntry, LogKind, LogSpec};
use uuid::Uuid;

pub fn router() -> Router<App> {
    Router::new()
        .route("/bikes", get(list).post(create))
        .route("/bikes/{id}", put(update).delete(remove))
        .route("/bikes/{id}/photos", post(add_photo))
        .route("/bikes/{id}/photos/{photo}", delete(remove_photo))
        .route("/bikes/{id}/photos/{photo}/cover", post(set_cover))
        .route("/bikes/{id}/log", get(log).post(add_log))
        .route("/bikes/{id}/log/{entry}", delete(remove_log))
        .route("/bikes/{id}/log/{entry}/photo", post(log_photo))
        .route("/photos/{photo}", get(photo))
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    brand: String,
    model: String,
    year: Option<i32>,
    cc: Option<i32>,
    nickname: Option<String>,
    plate: Option<String>,
    odometer_km: i32,
    oil_km: Option<i32>,
    oil_every_km: Option<i32>,
    main: bool,
    ridden_km: f64,
    photos: Vec<Uuid>,
}

async fn load(app: &App, me: Uuid) -> Result<Json<Vec<Bike>>> {
    let rows: Vec<Row> = sqlx::query_as(
        "select b.id, b.brand, b.model, b.year, b.cc, b.nickname, b.plate, b.odometer_km,
                b.oil_km, b.oil_every_km, b.main,
                coalesce((select sum(distance_m) from rides r
                          where r.bike_id = b.id and r.verdict in ('verified','unranked')), 0) / 1000 as ridden_km,
                array(select p.id from bike_photos p where p.bike_id = b.id
                      order by p.cover desc, p.created_at) as photos
         from bikes b where b.user_id = $1 order by b.main desc, b.created_at",
    )
    .bind(me)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| Bike {
                id: r.id,
                ridden_km: r.ridden_km,
                photos: r.photos,
                spec: BikeSpec {
                    brand: r.brand,
                    model: r.model,
                    year: r.year,
                    cc: r.cc,
                    nickname: r.nickname,
                    plate: r.plate,
                    odometer_km: r.odometer_km,
                    oil_km: r.oil_km,
                    oil_every_km: r.oil_every_km,
                    main: r.main,
                },
            })
            .collect(),
    ))
}

async fn list(State(app): State<App>, User(me): User) -> Result<Json<Vec<Bike>>> {
    load(&app, me).await
}

fn optional(s: Option<String>, what: &str, max: usize) -> Result<Option<String>> {
    s.filter(|s| !s.trim().is_empty())
        .map(|s| clean_name(&s, what, max))
        .transpose()
}

fn check(mut b: BikeSpec) -> Result<BikeSpec> {
    b.brand = clean_name(&b.brand, "Merek", 40)?;
    b.model = clean_name(&b.model, "Model", 60)?;
    b.nickname = optional(b.nickname, "Julukan", 30)?;
    b.plate = optional(b.plate, "Plat nomor", 14)?.map(|p| p.to_uppercase());
    if b.year.is_some_and(|y| !(1900..=2100).contains(&y)) {
        return Err(bad("Tahun tidak valid"));
    }
    let km = 0..=2_000_000;
    if b.cc.is_some_and(|c| !(0..=3000).contains(&c))
        || !km.contains(&b.odometer_km)
        || b.oil_km.is_some_and(|k| !km.contains(&k))
        || b.oil_every_km.is_some_and(|k| !(100..=30_000).contains(&k))
    {
        return Err(bad("Angka tidak valid"));
    }
    Ok(b)
}

/// Inserts when `id` is new, otherwise replaces the rider's own bike.
async fn save(app: &App, me: Uuid, id: Uuid, b: BikeSpec) -> Result<Json<Vec<Bike>>> {
    let b = check(b)?;
    let mut tx = app.db.begin().await?;
    let others: i64 =
        sqlx::query_scalar("select count(*) from bikes where user_id = $1 and id <> $2")
            .bind(me)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if others >= 30 {
        return Err(bad("Garasi penuh, maksimal 30 motor"));
    }
    if b.main {
        sqlx::query("update bikes set main = false where user_id = $1")
            .bind(me)
            .execute(&mut *tx)
            .await?;
    }
    let done = sqlx::query(
        "insert into bikes (id, user_id, brand, model, year, cc, nickname, plate, odometer_km, oil_km, oil_every_km, main)
         values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
         on conflict (id) do update set brand=$3, model=$4, year=$5, cc=$6, nickname=$7, plate=$8,
           odometer_km=$9, oil_km=$10, oil_every_km=$11, main=$12
         where bikes.user_id = $2",
    )
    .bind(id)
    .bind(me)
    .bind(b.brand)
    .bind(b.model)
    .bind(b.year)
    .bind(b.cc)
    .bind(b.nickname)
    .bind(b.plate)
    .bind(b.odometer_km)
    .bind(b.oil_km)
    .bind(b.oil_every_km)
    .bind(b.main)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(not_found());
    }
    ensure_main(&mut tx, me).await?;
    tx.commit().await?;
    load(app, me).await
}

/// There is always exactly one main bike while the garage is not empty.
async fn ensure_main(tx: &mut sqlx::PgConnection, me: Uuid) -> Result<()> {
    sqlx::query(
        "update bikes set main = true
         where id = (select id from bikes where user_id = $1 order by created_at limit 1)
           and not exists (select 1 from bikes where user_id = $1 and main)",
    )
    .bind(me)
    .execute(tx)
    .await?;
    Ok(())
}

async fn create(
    State(app): State<App>,
    User(me): User,
    Json(b): Json<BikeSpec>,
) -> Result<Json<Vec<Bike>>> {
    save(&app, me, Uuid::new_v4(), b).await
}

async fn update(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<BikeSpec>,
) -> Result<Json<Vec<Bike>>> {
    require_mine(&app, me, id).await?;
    save(&app, me, id, b).await
}

async fn remove(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let mut tx = app.db.begin().await?;
    sqlx::query("delete from bikes where id = $1 and user_id = $2")
        .bind(id)
        .bind(me)
        .execute(&mut *tx)
        .await?;
    ensure_main(&mut tx, me).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn require_mine(app: &App, me: Uuid, bike: Uuid) -> Result<()> {
    let mine: bool =
        sqlx::query_scalar("select exists(select 1 from bikes where id = $1 and user_id = $2)")
            .bind(bike)
            .bind(me)
            .fetch_one(&app.db)
            .await?;
    if mine { Ok(()) } else { Err(not_found()) }
}

// ---- Photos ----

const MAX_PHOTOS: i64 = 12;
const MAX_JPEG: usize = 1_500_000;

/// The app sends a scaled down JPEG without the camera's metadata.
pub fn check_jpeg(jpeg: &[u8]) -> Result<()> {
    if !jpeg.starts_with(&[0xff, 0xd8, 0xff]) || jpeg.len() > MAX_JPEG {
        return Err(bad("Foto tidak bisa dibaca atau terlalu besar"));
    }
    Ok(())
}

/// Stores a photo of the bike and returns its id.
async fn store_photo(app: &App, bike: Uuid, jpeg: &[u8]) -> Result<Uuid> {
    check_jpeg(jpeg)?;
    let n: i64 = sqlx::query_scalar("select count(*) from bike_photos where bike_id = $1")
        .bind(bike)
        .fetch_one(&app.db)
        .await?;
    if n >= MAX_PHOTOS {
        return Err(bad("Maksimal 12 foto per motor. Hapus yang lama dulu."));
    }
    let id =
        sqlx::query_scalar("insert into bike_photos (bike_id, jpeg) values ($1, $2) returning id")
            .bind(bike)
            .bind(jpeg)
            .fetch_one(&app.db)
            .await?;
    ensure_cover(app, bike).await?;
    Ok(id)
}

async fn add_photo(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    jpeg: Bytes,
) -> Result<Json<Vec<Bike>>> {
    require_mine(&app, me, id).await?;
    store_photo(&app, id, &jpeg).await?;
    load(&app, me).await
}

/// There is always exactly one cover while a bike has photos.
async fn ensure_cover(app: &App, bike: Uuid) -> Result<()> {
    sqlx::query(
        "update bike_photos set cover = true
         where id = (select id from bike_photos where bike_id = $1 order by created_at limit 1)
           and not exists (select 1 from bike_photos where bike_id = $1 and cover)",
    )
    .bind(bike)
    .execute(&app.db)
    .await?;
    Ok(())
}

async fn remove_photo(
    State(app): State<App>,
    User(me): User,
    Path((id, photo)): Path<(Uuid, Uuid)>,
) -> Result<Json<Vec<Bike>>> {
    require_mine(&app, me, id).await?;
    sqlx::query("delete from bike_photos where id = $1 and bike_id = $2")
        .bind(photo)
        .bind(id)
        .execute(&app.db)
        .await?;
    ensure_cover(&app, id).await?;
    load(&app, me).await
}

async fn set_cover(
    State(app): State<App>,
    User(me): User,
    Path((id, photo)): Path<(Uuid, Uuid)>,
) -> Result<Json<Vec<Bike>>> {
    require_mine(&app, me, id).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("update bike_photos set cover = false where bike_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let r = sqlx::query("update bike_photos set cover = true where id = $1 and bike_id = $2")
        .bind(photo)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if r.rows_affected() == 0 {
        return Err(not_found());
    }
    tx.commit().await?;
    load(&app, me).await
}

/// Image tags cannot send a token. The random id, only handed to the owner and
/// their groups, is the key.
async fn photo(State(app): State<App>, Path(id): Path<Uuid>) -> Result<impl IntoResponse> {
    let jpeg: Vec<u8> = sqlx::query_scalar("select jpeg from bike_photos where id = $1")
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

// ---- Service and modifications ----

#[derive(sqlx::FromRow)]
struct LogRow {
    id: Uuid,
    kind: String,
    part: String,
    title: Option<String>,
    note: Option<String>,
    link: Option<String>,
    cost: Option<i32>,
    km: Option<i32>,
    day: NaiveDate,
    photo: Option<Uuid>,
}

async fn load_log(app: &App, bike: Uuid) -> Result<Json<Vec<LogEntry>>> {
    let rows: Vec<LogRow> = sqlx::query_as(
        "select id, kind, part, title, note, link, cost, km, day, photo from bike_log
         where bike_id = $1 order by day desc, created_at desc",
    )
    .bind(bike)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| LogEntry {
                id: r.id,
                spec: LogSpec {
                    kind: if r.kind == "mod" {
                        LogKind::Mod
                    } else {
                        LogKind::Service
                    },
                    part: r.part,
                    title: r.title,
                    note: r.note,
                    link: r.link,
                    cost: r.cost,
                    km: r.km,
                    day: r.day.to_string(),
                    photo: r.photo,
                },
            })
            .collect(),
    ))
}

async fn log(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<LogEntry>>> {
    require_mine(&app, me, id).await?;
    load_log(&app, id).await
}

async fn add_log(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<LogSpec>,
) -> Result<Json<Vec<LogEntry>>> {
    require_mine(&app, me, id).await?;
    let day: NaiveDate = b.day.parse().map_err(|_| bad("Tanggal tidak valid"))?;
    let part = clean_name(&b.part, "Jenis", 30)?;
    let title = optional(b.title, "Nama", 80)?;
    let note = optional(b.note, "Catatan", 500)?;
    let link = optional(b.link, "Tautan", 500)?;
    if link
        .as_ref()
        .is_some_and(|l| !l.starts_with("https://") && !l.starts_with("http://"))
    {
        return Err(bad("Tautan harus diawali https://"));
    }
    if b.cost.is_some_and(|c| c < 0) || b.km.is_some_and(|k| !(0..=2_000_000).contains(&k)) {
        return Err(bad("Angka tidak valid"));
    }
    let n: i64 = sqlx::query_scalar("select count(*) from bike_log where bike_id = $1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    if n >= 500 {
        return Err(bad("Catatan motor ini sudah penuh"));
    }
    let kind = match b.kind {
        LogKind::Service => "service",
        LogKind::Mod => "mod",
    };
    sqlx::query(
        "insert into bike_log (bike_id, kind, part, title, note, link, cost, km, day)
         values ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(id)
    .bind(kind)
    .bind(&part)
    .bind(title)
    .bind(note)
    .bind(link)
    .bind(b.cost)
    .bind(b.km)
    .bind(day)
    .execute(&app.db)
    .await?;
    // Keeps the oil reminder on the bike in step with the log.
    if let (LogKind::Service, "oil", Some(km)) = (b.kind, part.as_str(), b.km) {
        sqlx::query(
            "update bikes set oil_km = greatest($2, coalesce(oil_km, 0)), oil_every_km = coalesce(oil_every_km, 2500),
                    odometer_km = greatest(odometer_km, $2)
             where id = $1",
        )
        .bind(id)
        .bind(km)
        .execute(&app.db)
        .await?;
    }
    load_log(&app, id).await
}

/// A picture of the result, which also joins the bike's photos.
async fn log_photo(
    State(app): State<App>,
    User(me): User,
    Path((id, entry)): Path<(Uuid, Uuid)>,
    jpeg: Bytes,
) -> Result<Json<Vec<LogEntry>>> {
    require_mine(&app, me, id).await?;
    let exists: bool =
        sqlx::query_scalar("select exists(select 1 from bike_log where id = $1 and bike_id = $2)")
            .bind(entry)
            .bind(id)
            .fetch_one(&app.db)
            .await?;
    if !exists {
        return Err(not_found());
    }
    let photo = store_photo(&app, id, &jpeg).await?;
    sqlx::query("update bike_log set photo = $2 where id = $1")
        .bind(entry)
        .bind(photo)
        .execute(&app.db)
        .await?;
    load_log(&app, id).await
}

async fn remove_log(
    State(app): State<App>,
    User(me): User,
    Path((id, entry)): Path<(Uuid, Uuid)>,
) -> Result<Json<Vec<LogEntry>>> {
    require_mine(&app, me, id).await?;
    sqlx::query("delete from bike_log where id = $1 and bike_id = $2")
        .bind(entry)
        .bind(id)
        .execute(&app.db)
        .await?;
    load_log(&app, id).await
}
