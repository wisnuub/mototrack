use crate::{
    App,
    auth::{User, clean_name},
    error::{Result, bad, not_found},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use moto_shared::api::{Bike, BikeSpec};
use uuid::Uuid;

pub fn router() -> Router<App> {
    Router::new()
        .route("/bikes", get(list).post(create))
        .route("/bikes/{id}", put(update).delete(remove))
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
}

async fn load(app: &App, me: Uuid) -> Result<Json<Vec<Bike>>> {
    let rows: Vec<Row> = sqlx::query_as(
        "select b.id, b.brand, b.model, b.year, b.cc, b.nickname, b.plate, b.odometer_km,
                b.oil_km, b.oil_every_km, b.main,
                coalesce((select sum(distance_m) from rides r
                          where r.bike_id = b.id and r.verdict in ('verified','unranked')), 0) / 1000 as ridden_km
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
    let mine: bool =
        sqlx::query_scalar("select exists(select 1 from bikes where id = $1 and user_id = $2)")
            .bind(id)
            .bind(me)
            .fetch_one(&app.db)
            .await?;
    if mine {
        save(&app, me, id, b).await
    } else {
        Err(not_found())
    }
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
