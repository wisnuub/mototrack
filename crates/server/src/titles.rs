//! Last month's number one on each board carries a title through this month.

use crate::{App, error::Result};
use moto_shared::api::{HofBoard, Holder};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// The holders, worked out again every few minutes. A new month shows up
/// that much late.
#[derive(Default)]
pub struct Titles(Mutex<Option<(Instant, Arc<Vec<Holder>>)>>);

impl Titles {
    /// Work them out again on the next ask.
    pub fn forget(&self) {
        *self.0.lock().unwrap() = None;
    }
}

const FRESH: Duration = Duration::from_secs(600);

#[derive(sqlx::FromRow)]
struct Row {
    board: String,
    id: Uuid,
    name: String,
    avatar: Option<Uuid>,
    value: f64,
}

/// Each board's number one of the month before this one, in WIB. Ties go to
/// whoever rode further, so a title has one holder.
const SQL: &str = "with w as (
    select (date_trunc('month', now() at time zone 'Asia/Jakarta') - interval '1 month') at time zone 'Asia/Jakarta' as since,
           date_trunc('month', now() at time zone 'Asia/Jakarta') at time zone 'Asia/Jakarta' as until
  ), v as (
    select r.* from w, rides r join users u on u.id = r.user_id
    where r.verdict = 'verified' and not u.hof_hidden and r.started_at >= w.since and r.started_at < w.until
  ), s as (
    select 'distance' as board, user_id, sum(distance_m) / 1000 as value, sum(distance_m) as tie
    from v group by user_id
    union all
    select 'longest', user_id, max(distance_m) / 1000, sum(distance_m) from v group by user_id
    union all
    select 'days', user_id, count(distinct (started_at at time zone 'Asia/Jakarta')::date)::float8, sum(distance_m)
    from v group by user_id
    union all
    select 'helpers', e.user_id, count(*)::float8, count(distinct e.id)::float8
    from w, events e
    join event_going x on x.event_id = e.id and x.user_id <> e.user_id
    join users u on u.id = e.user_id
    where e.kind = 'info' and not u.hof_hidden and e.created_at >= w.since and e.created_at < w.until
    group by e.user_id
  ), t as (
    select s.*, row_number() over (partition by board order by value desc, tie desc, user_id) as n from s
  )
  select t.board, u.id, u.name, a.id as avatar, t.value::float8 as value
  from t join users u on u.id = t.user_id left join avatars a on a.user_id = u.id
  where t.n = 1";

fn board(s: &str) -> Option<HofBoard> {
    Some(match s {
        "distance" => HofBoard::Distance,
        "longest" => HofBoard::Longest,
        "days" => HofBoard::Days,
        "helpers" => HofBoard::Helpers,
        _ => return None,
    })
}

/// This month's holders, in the order of [`HofBoard::TITLED`].
pub async fn holders(app: &App) -> Result<Arc<Vec<Holder>>> {
    if let Some((at, h)) = &*app.titles.0.lock().unwrap()
        && at.elapsed() < FRESH
    {
        return Ok(h.clone());
    }
    let rows: Vec<Row> = sqlx::query_as(SQL).fetch_all(&app.db).await?;
    let mut h: Vec<Holder> = rows
        .into_iter()
        .filter_map(|r| {
            Some(Holder {
                board: board(&r.board)?,
                id: r.id,
                name: r.name,
                avatar: r.avatar,
                value: r.value,
            })
        })
        .collect();
    h.sort_by_key(|h| HofBoard::TITLED.iter().position(|b| *b == h.board));
    let h = Arc::new(h);
    *app.titles.0.lock().unwrap() = Some((Instant::now(), h.clone()));
    Ok(h)
}

/// Titles by rider.
pub async fn by_rider(app: &App) -> Result<HashMap<Uuid, Vec<HofBoard>>> {
    let mut m: HashMap<Uuid, Vec<HofBoard>> = HashMap::new();
    for h in holders(app).await?.iter() {
        m.entry(h.id).or_default().push(h.board);
    }
    Ok(m)
}

pub async fn of(app: &App, rider: Uuid) -> Result<Vec<HofBoard>> {
    Ok(by_rider(app).await?.remove(&rider).unwrap_or_default())
}
