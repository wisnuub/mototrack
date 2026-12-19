//! Profile photos and what other riders may see of someone.

use crate::{
    App,
    auth::{User, load_me},
    error::{Result, not_found},
    garage::check_jpeg,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::header,
    response::IntoResponse,
    routing::{get, post},
};
use moto_shared::api::{Badge, Me, Rider, RiderBike, RiderMod};
use std::collections::HashMap;
use uuid::Uuid;

pub fn router() -> Router<App> {
    Router::new()
        .route("/me/avatar", post(set_avatar).delete(remove_avatar))
        .route("/avatars/{id}", get(avatar))
        .route("/riders/{id}", get(rider))
}

async fn set_avatar(State(app): State<App>, User(me): User, jpeg: Bytes) -> Result<Json<Me>> {
    check_jpeg(&jpeg)?;
    // A new id each time, so every cache picks up the new face.
    sqlx::query(
        "insert into avatars (user_id, jpeg) values ($1, $2)
         on conflict (user_id) do update set id = gen_random_uuid(), jpeg = $2, created_at = now()",
    )
    .bind(me)
    .bind(&jpeg[..])
    .execute(&app.db)
    .await?;
    Ok(Json(load_me(&app, me).await?))
}

async fn remove_avatar(State(app): State<App>, User(me): User) -> Result<Json<Me>> {
    sqlx::query("delete from avatars where user_id = $1")
        .bind(me)
        .execute(&app.db)
        .await?;
    Ok(Json(load_me(&app, me).await?))
}

/// Like bike photos: image tags cannot send a token, the random id is the key.
async fn avatar(State(app): State<App>, Path(id): Path<Uuid>) -> Result<impl IntoResponse> {
    let jpeg: Vec<u8> = sqlx::query_scalar("select jpeg from avatars where id = $1")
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

#[derive(sqlx::FromRow)]
struct BikeRow {
    id: Uuid,
    brand: String,
    model: String,
    year: Option<i32>,
    nickname: Option<String>,
    photos: Vec<Uuid>,
}

#[derive(sqlx::FromRow)]
struct ModRow {
    bike_id: Uuid,
    part: String,
    title: Option<String>,
    photo: Option<Uuid>,
    day: chrono::NaiveDate,
}

/// Name, photo, bikes and their modifications. Plates, costs, notes and shop
/// links stay private.
async fn rider(State(app): State<App>, User(_): User, Path(id): Path<Uuid>) -> Result<Json<Rider>> {
    let (name, username, hidden, avatar, badge): (
        String,
        Option<String>,
        bool,
        Option<Uuid>,
        Option<String>,
    ) = sqlx::query_as(
        "select u.name, u.username, u.hof_hidden, a.id, u.badge
             from users u left join avatars a on a.user_id = u.id where u.id = $1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(not_found)?;
    let km: f64 = sqlx::query_scalar(
        "select coalesce(sum(distance_m), 0)::float8 / 1000 from rides
         where user_id = $1 and verdict = 'verified'",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    let thanks: i64 = sqlx::query_scalar(
        "select count(*) from event_going x join events e on e.id = x.event_id
         where e.user_id = $1 and e.kind = 'info' and x.user_id <> $1",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    let bikes: Vec<BikeRow> = sqlx::query_as(
        "select b.id, b.brand, b.model, b.year, b.nickname,
                array(select p.id from bike_photos p where p.bike_id = b.id
                      order by p.cover desc, p.created_at) as photos
         from bikes b where b.user_id = $1 order by b.main desc, b.created_at",
    )
    .bind(id)
    .fetch_all(&app.db)
    .await?;
    let ids: Vec<Uuid> = bikes.iter().map(|b| b.id).collect();
    let rows: Vec<ModRow> = sqlx::query_as(
        "select bike_id, part, title, photo, day from bike_log
         where bike_id = any($1) and kind = 'mod' order by day desc, created_at desc",
    )
    .bind(&ids)
    .fetch_all(&app.db)
    .await?;
    let mut mods: HashMap<Uuid, Vec<RiderMod>> = HashMap::new();
    for m in rows {
        mods.entry(m.bike_id).or_default().push(RiderMod {
            part: m.part,
            title: m.title,
            photo: m.photo,
            day: m.day.to_string(),
        });
    }
    Ok(Json(Rider {
        id,
        name,
        username,
        avatar,
        verified_km: (!hidden).then_some(km),
        thanks,
        badge: Badge::parse(badge.as_deref()),
        titles: crate::titles::of(&app, id).await?,
        bikes: bikes
            .into_iter()
            .map(|b| RiderBike {
                mods: mods.remove(&b.id).unwrap_or_default(),
                brand: b.brand,
                model: b.model,
                year: b.year,
                nickname: b.nickname,
                photos: b.photos,
            })
            .collect(),
    }))
}
