use crate::{App, auth::User, error::Result};
use axum::{
    Json, Router,
    extract::{Query, State},
    routing::get,
};
use moto_shared::api::*;
use serde::Deserialize;
use uuid::Uuid;

pub fn router() -> Router<App> {
    Router::new().route("/hof", get(hof))
}

#[derive(Deserialize)]
struct Q {
    board: HofBoard,
    period: HofPeriod,
}

#[derive(sqlx::FromRow)]
struct Row {
    rank: i64,
    id: Uuid,
    name: String,
    detail: Option<String>,
    brand: Option<String>,
    avatar: Option<Uuid>,
    value: f64,
    badge: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ChampionRow {
    month: String,
    name: String,
    model: Option<String>,
    brand: Option<String>,
    km: f64,
}

/// Verified rides of visible riders in the period, months counted in WIB.
macro_rules! rides {
    () => {
        "with p as (
           select case $1 when 'all' then '-infinity'::timestamptz
                  else date_trunc($1, now() at time zone 'Asia/Jakarta') at time zone 'Asia/Jakarta' end as since
         ), v as (
           select r.* from p, rides r join users u on u.id = r.user_id
           where r.verdict = 'verified' and not u.hof_hidden and r.started_at >= p.since
         ) "
    };
}

macro_rules! riders {
    ($value:literal) => {
        concat!(
            rides!(),
            ", t as (select user_id, (",
            $value,
            ")::float8 as value from v group by user_id)
             select rank() over (order by t.value desc) as rank, u.id, u.name, b.model as detail, b.brand, a.id as avatar, t.value, u.badge
             from t join users u on u.id = t.user_id
             left join bikes b on b.user_id = u.id and b.main
             left join avatars a on a.user_id = u.id
             order by rank, u.name limit 100"
        )
    };
}

async fn hof(State(app): State<App>, User(me): User, Query(q): Query<Q>) -> Result<Json<Hof>> {
    let sql = match q.board {
        HofBoard::Distance => riders!("sum(distance_m) / 1000"),
        HofBoard::Longest => riders!("max(distance_m) / 1000"),
        HofBoard::Days => riders!("count(distinct (started_at at time zone 'Asia/Jakarta')::date)"),
        // Thanks from others for road news shared in the period.
        HofBoard::Helpers => "with p as (
               select case $1 when 'all' then '-infinity'::timestamptz
                      else date_trunc($1, now() at time zone 'Asia/Jakarta') at time zone 'Asia/Jakarta' end as since
             ), t as (
               select e.user_id, count(*)::float8 as value, count(distinct e.id) as n
               from p, events e join event_going x on x.event_id = e.id and x.user_id <> e.user_id
               where e.kind = 'info' and e.created_at >= p.since
               group by e.user_id
             )
             select rank() over (order by t.value desc) as rank, u.id, u.name,
                    t.n || ' info jalan' as detail, b.brand, a.id as avatar, t.value, u.badge
             from t join users u on u.id = t.user_id
             left join bikes b on b.user_id = u.id and b.main
             left join avatars a on a.user_id = u.id
             where not u.hof_hidden
             order by rank, u.name limit 100",
        // Only kilometres ridden while a member count for the group.
        HofBoard::Groups => concat!(
            rides!(),
            ", t as (select m.group_id, (sum(v.distance_m) / 1000)::float8 as value, count(distinct v.user_id) as n
                     from v join members m on m.user_id = v.user_id and v.started_at >= m.joined_at
                     group by m.group_id)
             select rank() over (order by t.value desc) as rank, g.id, g.name,
                    t.n || ' rider' as detail, null::text as brand, null::uuid as avatar, t.value, null::text as badge
             from t join groups g on g.id = t.group_id order by rank, g.name limit 100"
        ),
    };
    let period = match q.period {
        HofPeriod::Month => "month",
        HofPeriod::Year => "year",
        HofPeriod::All => "all",
    };
    let rows: Vec<Row> = sqlx::query_as(sql).bind(period).fetch_all(&app.db).await?;
    let champions: Vec<ChampionRow> = sqlx::query_as(
        "with m as (
           select date_trunc('month', r.started_at at time zone 'Asia/Jakarta') as month, r.user_id,
                  (sum(r.distance_m) / 1000)::float8 as km
           from rides r join users u on u.id = r.user_id
           where r.verdict = 'verified' and not u.hof_hidden
           group by 1, 2
         )
         select distinct on (m.month) to_char(m.month, 'YYYY-MM-DD') as month, u.name, b.model, b.brand, m.km
         from m join users u on u.id = m.user_id left join bikes b on b.user_id = u.id and b.main
         where m.month < date_trunc('month', now() at time zone 'Asia/Jakarta')
         order by m.month desc, m.km desc limit 12",
    )
    .fetch_all(&app.db)
    .await?;
    let holders = crate::titles::holders(&app).await?;
    let titles = crate::titles::by_rider(&app).await?;
    Ok(Json(Hof {
        holders: holders.to_vec(),
        rows: rows
            .into_iter()
            .map(|r| HofRow {
                me: r.id == me || (q.board == HofBoard::Groups && app.hub.is_member(r.id, me)),
                rank: r.rank,
                id: r.id,
                name: r.name,
                detail: r.detail,
                bike_brand: r.brand,
                avatar: r.avatar,
                value: r.value,
                badge: Badge::parse(r.badge.as_deref()),
                titles: match q.board {
                    HofBoard::Groups => Vec::new(),
                    _ => titles.get(&r.id).cloned().unwrap_or_default(),
                },
            })
            .collect(),
        champions: champions
            .into_iter()
            .map(|c| Champion {
                month: c.month,
                name: c.name,
                bike: c.model,
                bike_brand: c.brand,
                distance_km: c.km,
            })
            .collect(),
    }))
}
