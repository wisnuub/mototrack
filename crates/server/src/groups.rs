use crate::{
    App,
    auth::{User, clean_name},
    error::{Result, bad, forbidden, is_duplicate, not_found},
    now_ms,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post, put},
};
use chrono::{DateTime, Utc};
use moto_shared::{
    api::*,
    geo::valid_latlng,
    route::NewPlan,
    ws::{ChatMessage, MessageKind, ServerMsg},
};
use rand::Rng;
use serde::Deserialize;
use std::collections::HashMap;
use uuid::Uuid;

const MAX_GROUPS: i64 = 20;
const MAX_MEMBERS: i64 = 100;

pub fn router() -> Router<App> {
    Router::new()
        .route("/groups", get(list).post(create))
        .route("/groups/join", post(join))
        .route("/groups/{id}", get(one).patch(patch).delete(leave))
        .route("/groups/{id}/code", post(new_code))
        .route("/groups/{id}/plan", put(share_plan))
        .route("/groups/{id}/members/{user}", delete(kick))
        .route("/groups/{id}/messages", get(messages).post(send))
        .route("/groups/{id}/read", post(read))
        .route("/sos", post(sos_start).delete(sos_end))
}

/// Loads every group into the hub at startup.
pub async fn load_all(app: &App) -> anyhow::Result<()> {
    let rows: Vec<(Uuid, Uuid, bool)> =
        sqlx::query_as("select group_id, user_id, sharing from members")
            .fetch_all(&app.db)
            .await?;
    let mut groups: HashMap<Uuid, HashMap<Uuid, bool>> = HashMap::new();
    for (g, u, s) in rows {
        groups.entry(g).or_default().insert(u, s);
    }
    for (g, m) in groups {
        app.hub.set_group(g, m);
    }
    Ok(())
}

async fn sync_hub(app: &App, group: Uuid) -> Result<()> {
    let rows: Vec<(Uuid, bool)> =
        sqlx::query_as("select user_id, sharing from members where group_id = $1")
            .bind(group)
            .fetch_all(&app.db)
            .await?;
    app.hub.set_group(group, rows.into_iter().collect());
    Ok(())
}

pub(crate) fn require_member(app: &App, group: Uuid, user: Uuid) -> Result<()> {
    if app.hub.is_member(group, user) {
        Ok(())
    } else {
        Err(not_found())
    }
}

#[derive(sqlx::FromRow)]
struct GroupRow {
    id: Uuid,
    name: String,
    code: String,
    owner_id: Uuid,
    dest_name: Option<String>,
    dest_lat: Option<f64>,
    dest_lng: Option<f64>,
    plan: Option<String>,
    sharing: bool,
    unread: i64,
}

#[derive(sqlx::FromRow)]
struct MemberRow {
    group_id: Uuid,
    id: Uuid,
    name: String,
    username: Option<String>,
    brand: Option<String>,
    model: Option<String>,
    plate: Option<String>,
    photo: Option<Uuid>,
    avatar: Option<Uuid>,
    sos: bool,
    badge: Option<String>,
}

async fn load(app: &App, user: Uuid, only: Option<Uuid>) -> Result<Vec<Group>> {
    let groups: Vec<GroupRow> = sqlx::query_as(
        "select g.id, g.name, g.code, g.owner_id, g.dest_name, g.dest_lat, g.dest_lng, g.plan, m.sharing,
                (select count(*) from messages x
                  where x.group_id = g.id and x.id > m.read_id and x.user_id <> $1
                  and x.kind <> 'system') as unread
         from members m join groups g on g.id = m.group_id
         where m.user_id = $1 and ($2::uuid is null or g.id = $2)
         order by m.joined_at",
    )
    .bind(user)
    .bind(only)
    .fetch_all(&app.db)
    .await?;
    let ids: Vec<Uuid> = groups.iter().map(|g| g.id).collect();
    let rows: Vec<MemberRow> = sqlx::query_as(
        "select m.group_id, u.id, u.name, u.username, b.brand, b.model, b.plate, p.id as photo,
                a.id as avatar, s.user_id is not null as sos, u.badge
         from members m
         join users u on u.id = m.user_id
         left join bikes b on b.user_id = u.id and b.main
         left join bike_photos p on p.bike_id = b.id and p.cover
         left join avatars a on a.user_id = u.id
         left join sos s on s.user_id = u.id
         where m.group_id = any($1)
         order by u.name",
    )
    .bind(&ids)
    .fetch_all(&app.db)
    .await?;
    let now = now_ms();
    let titles = crate::titles::by_rider(app).await?;
    let mut meetups = crate::meetups::load(app, &ids).await?;
    let mut members: HashMap<Uuid, Vec<MemberRow>> = HashMap::new();
    for r in rows {
        members.entry(r.group_id).or_default().push(r);
    }
    Ok(groups
        .into_iter()
        .map(|g| Group {
            members: members
                .remove(&g.id)
                .unwrap_or_default()
                .into_iter()
                .map(|m| Member {
                    owner: m.id == g.owner_id,
                    last: app.hub.last_pos(g.id, m.id, now),
                    id: m.id,
                    name: m.name,
                    username: m.username,
                    bike_brand: m.brand,
                    bike_model: m.model,
                    plate: m.plate,
                    bike_photo: m.photo,
                    avatar: m.avatar,
                    sos: m.sos,
                    badge: Badge::parse(m.badge.as_deref()),
                    titles: titles.get(&m.id).cloned().unwrap_or_default(),
                })
                .collect(),
            id: g.id,
            name: g.name,
            code: g.code,
            owner: g.owner_id,
            destination: match (g.dest_name, g.dest_lat, g.dest_lng) {
                (Some(name), Some(lat), Some(lng)) => Some(Place { name, lat, lng }),
                _ => None,
            },
            plan: g.plan.and_then(|p| serde_json::from_str(&p).ok()),
            meetup: meetups.remove(&g.id),
            sharing: g.sharing,
            unread: g.unread,
        })
        .collect())
}

async fn load_one(app: &App, user: Uuid, group: Uuid) -> Result<Json<Group>> {
    load(app, user, Some(group))
        .await?
        .pop()
        .map(Json)
        .ok_or_else(not_found)
}

async fn list(State(app): State<App>, User(me): User) -> Result<Json<Vec<Group>>> {
    Ok(Json(load(&app, me, None).await?))
}

async fn one(State(app): State<App>, User(me): User, Path(id): Path<Uuid>) -> Result<Json<Group>> {
    load_one(&app, me, id).await
}

/// Six characters without look-alikes, easy to read out over an intercom.
fn random_code() -> String {
    const ABC: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let mut r = rand::rng();
    (0..6)
        .map(|_| ABC[r.random_range(0..ABC.len())] as char)
        .collect()
}

async fn check_group_count(app: &App, me: Uuid) -> Result<()> {
    let n: i64 = sqlx::query_scalar("select count(*) from members where user_id = $1")
        .bind(me)
        .fetch_one(&app.db)
        .await?;
    if n >= MAX_GROUPS {
        Err(bad("Maksimal 20 grup per akun"))
    } else {
        Ok(())
    }
}

async fn create(
    State(app): State<App>,
    User(me): User,
    Json(b): Json<NewGroup>,
) -> Result<Json<Group>> {
    let name = clean_name(&b.name, "Nama grup", 40)?;
    check_group_count(&app, me).await?;
    let mut tx = app.db.begin().await?;
    let id = loop {
        // "do nothing" keeps the transaction alive when a code is taken.
        let r: Option<Uuid> = sqlx::query_scalar(
            "insert into groups (name, code, owner_id) values ($1, $2, $3)
             on conflict do nothing returning id",
        )
        .bind(&name)
        .bind(random_code())
        .bind(me)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(id) = r {
            break id;
        }
    };
    sqlx::query("insert into members (group_id, user_id) values ($1, $2)")
        .bind(id)
        .bind(me)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    sync_hub(&app, id).await?;
    load_one(&app, me, id).await
}

async fn join(
    State(app): State<App>,
    User(me): User,
    Json(b): Json<JoinGroup>,
) -> Result<Json<Group>> {
    let code: String = b
        .code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_uppercase();
    let key = format!("join:{me}");
    app.limiter.check(&key, 20)?;
    let found: Option<Uuid> = sqlx::query_scalar("select id from groups where code = $1")
        .bind(&code)
        .fetch_optional(&app.db)
        .await?;
    let Some(id) = found else {
        app.limiter.hit(&key);
        return Err(bad("Kode grup tidak ditemukan"));
    };
    if !app.hub.is_member(id, me) {
        check_group_count(&app, me).await?;
        let n: i64 = sqlx::query_scalar("select count(*) from members where group_id = $1")
            .bind(id)
            .fetch_one(&app.db)
            .await?;
        if n >= MAX_MEMBERS {
            return Err(bad("Grup sudah penuh"));
        }
        // Old messages are history, not news.
        sqlx::query(
            "insert into members (group_id, user_id, read_id)
             values ($1, $2, coalesce((select max(id) from messages where group_id = $1), 0))
             on conflict do nothing",
        )
        .bind(id)
        .bind(me)
        .execute(&app.db)
        .await?;
        sync_hub(&app, id).await?;
        system_message(&app, id, me, "bergabung ke grup").await?;
    }
    load_one(&app, me, id).await
}

async fn owner_of(app: &App, group: Uuid) -> Result<Uuid> {
    sqlx::query_scalar("select owner_id from groups where id = $1")
        .bind(group)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(not_found)
}

async fn patch(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<GroupPatch>,
) -> Result<Json<Group>> {
    require_member(&app, id, me)?;
    if let Some(name) = b.name {
        if owner_of(&app, id).await? != me {
            return Err(forbidden());
        }
        let name = clean_name(&name, "Nama grup", 40)?;
        sqlx::query("update groups set name = $2 where id = $1")
            .bind(id)
            .bind(name)
            .execute(&app.db)
            .await?;
    }
    if let Some(sharing) = b.sharing {
        sqlx::query("update members set sharing = $3 where group_id = $1 and user_id = $2")
            .bind(id)
            .bind(me)
            .bind(sharing)
            .execute(&app.db)
            .await?;
    }
    if let Some(dest) = b.destination {
        let dest = match dest {
            Some(p) if !valid_latlng(p.lat, p.lng) => return Err(bad("Lokasi tidak valid")),
            Some(p) => Some(Place {
                name: clean_name(&p.name, "Nama tujuan", 80)?,
                ..p
            }),
            None => None,
        };
        sqlx::query("update groups set dest_name = $2, dest_lat = $3, dest_lng = $4, plan = null where id = $1")
            .bind(id)
            .bind(dest.as_ref().map(|p| &p.name))
            .bind(dest.as_ref().map(|p| p.lat))
            .bind(dest.as_ref().map(|p| p.lng))
            .execute(&app.db)
            .await?;
        let text = match &dest {
            Some(p) => format!("mengatur tujuan: {}", p.name),
            None => "menghapus tujuan".into(),
        };
        system_message(&app, id, me, &text).await?;
    }
    sync_hub(&app, id).await?;
    load_one(&app, me, id).await
}

/// Everyone in the group gets the same route; it ends at the destination.
async fn share_plan(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<NewPlan>,
) -> Result<Json<Group>> {
    require_member(&app, id, me)?;
    let p = crate::maps::make_plan(&app, me, b).await?;
    let d = p.stops.last().expect("a route has stops");
    sqlx::query(
        "update groups set dest_name = $2, dest_lat = $3, dest_lng = $4, plan = $5 where id = $1",
    )
    .bind(id)
    .bind(&d.name)
    .bind(d.lat)
    .bind(d.lng)
    .bind(serde_json::to_string(&p)?)
    .execute(&app.db)
    .await?;
    let text = format!("membagikan rute: {} ({:.0} km)", p.name, p.km);
    system_message(&app, id, me, &text).await?;
    sync_hub(&app, id).await?;
    load_one(&app, me, id).await
}

async fn new_code(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
) -> Result<Json<Group>> {
    if owner_of(&app, id).await? != me {
        return Err(forbidden());
    }
    loop {
        match sqlx::query("update groups set code = $2 where id = $1")
            .bind(id)
            .bind(random_code())
            .execute(&app.db)
            .await
        {
            Err(e) if is_duplicate(&e) => {}
            r => {
                r?;
                break;
            }
        }
    }
    load_one(&app, me, id).await
}

/// Removes someone and hands the group to the longest-standing member when the
/// owner leaves. An empty group disappears.
pub async fn remove_member(app: &App, group: Uuid, user: Uuid) -> Result<()> {
    let mut tx = app.db.begin().await?;
    sqlx::query("delete from members where group_id = $1 and user_id = $2")
        .bind(group)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    let heir: Option<Uuid> = sqlx::query_scalar(
        "select user_id from members where group_id = $1 order by joined_at limit 1",
    )
    .bind(group)
    .fetch_optional(&mut *tx)
    .await?;
    match heir {
        Some(h) => {
            sqlx::query("update groups set owner_id = $2 where id = $1 and owner_id = $3")
                .bind(group)
                .bind(h)
                .bind(user)
                .execute(&mut *tx)
                .await?
        }
        None => {
            sqlx::query("delete from groups where id = $1")
                .bind(group)
                .execute(&mut *tx)
                .await?
        }
    };
    tx.commit().await?;
    sync_hub(app, group).await
}

async fn leave(State(app): State<App>, User(me): User, Path(id): Path<Uuid>) -> Result<StatusCode> {
    require_member(&app, id, me)?;
    system_message(&app, id, me, "keluar dari grup").await?;
    remove_member(&app, id, me).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn kick(
    State(app): State<App>,
    User(me): User,
    Path((id, user)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    if owner_of(&app, id).await? != me || user == me {
        return Err(forbidden());
    }
    require_member(&app, id, user)?;
    system_message(&app, id, user, "dikeluarkan dari grup").await?;
    remove_member(&app, id, user).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Chat ----

#[derive(sqlx::FromRow)]
struct MessageRow {
    id: i64,
    group_id: Uuid,
    user_id: Uuid,
    name: String,
    kind: String,
    body: String,
    lat: Option<f64>,
    lng: Option<f64>,
    at: DateTime<Utc>,
}

impl From<MessageRow> for ChatMessage {
    fn from(m: MessageRow) -> Self {
        Self {
            id: m.id,
            group: m.group_id,
            user: m.user_id,
            name: m.name,
            kind: MessageKind::parse(&m.kind),
            body: m.body,
            lat: m.lat,
            lng: m.lng,
            at: m.at.timestamp_millis(),
        }
    }
}

async fn post_message(
    app: &App,
    group: Uuid,
    user: Uuid,
    kind: MessageKind,
    body: &str,
    at: Option<(f64, f64)>,
) -> Result<ChatMessage> {
    let m: ChatMessage = sqlx::query_as::<_, MessageRow>(
        "with m as (
           insert into messages (group_id, user_id, kind, body, lat, lng)
           values ($1,$2,$3,$4,$5,$6) returning *)
         select m.id, m.group_id, m.user_id, u.name, m.kind, m.body, m.lat, m.lng, m.at
         from m join users u on u.id = m.user_id",
    )
    .bind(group)
    .bind(user)
    .bind(kind.as_str())
    .bind(body)
    .bind(at.map(|p| p.0))
    .bind(at.map(|p| p.1))
    .fetch_one(&app.db)
    .await?
    .into();
    app.hub.send_group(group, &ServerMsg::Chat(m.clone()));
    Ok(m)
}

pub(crate) async fn system_message(app: &App, group: Uuid, user: Uuid, body: &str) -> Result<()> {
    post_message(app, group, user, MessageKind::System, body, None)
        .await
        .map(drop)
}

#[derive(Deserialize)]
struct Page {
    before: Option<i64>,
}

async fn messages(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Query(p): Query<Page>,
) -> Result<Json<Vec<ChatMessage>>> {
    require_member(&app, id, me)?;
    let mut rows: Vec<MessageRow> = sqlx::query_as(
        "select m.id, m.group_id, m.user_id, u.name, m.kind, m.body, m.lat, m.lng, m.at
         from messages m join users u on u.id = m.user_id
         where m.group_id = $1 and m.id < $2 order by m.id desc limit 60",
    )
    .bind(id)
    .bind(p.before.unwrap_or(i64::MAX))
    .fetch_all(&app.db)
    .await?;
    rows.reverse();
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

async fn send(
    State(app): State<App>,
    User(me): User,
    Path(id): Path<Uuid>,
    Json(b): Json<NewMessage>,
) -> Result<Json<ChatMessage>> {
    require_member(&app, id, me)?;
    if !matches!(
        b.kind,
        MessageKind::Text | MessageKind::Quick | MessageKind::Location
    ) {
        return Err(forbidden());
    }
    let body = b.body.trim();
    let at = b.lat.zip(b.lng).filter(|p| valid_latlng(p.0, p.1));
    if b.kind == MessageKind::Location && at.is_none() {
        return Err(bad("Lokasi tidak valid"));
    }
    if body.is_empty() && at.is_none() {
        return Err(bad("Pesan kosong"));
    }
    if body.chars().count() > 2000 {
        return Err(bad("Pesan terlalu panjang"));
    }
    Ok(Json(post_message(&app, id, me, b.kind, body, at).await?))
}

async fn read(State(app): State<App>, User(me): User, Path(id): Path<Uuid>) -> Result<StatusCode> {
    sqlx::query(
        "update members set read_id = coalesce((select max(id) from messages where group_id = $1), 0)
         where group_id = $1 and user_id = $2",
    )
    .bind(id)
    .bind(me)
    .execute(&app.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- SOS ----

async fn my_groups(app: &App, me: Uuid) -> Result<Vec<Uuid>> {
    Ok(
        sqlx::query_scalar("select group_id from members where user_id = $1")
            .bind(me)
            .fetch_all(&app.db)
            .await?,
    )
}

async fn sos_start(
    State(app): State<App>,
    User(me): User,
    Json(b): Json<SosBody>,
) -> Result<StatusCode> {
    let at = b.lat.zip(b.lng).filter(|p| valid_latlng(p.0, p.1));
    let fresh: bool = sqlx::query_scalar(
        "insert into sos (user_id, lat, lng) values ($1,$2,$3)
         on conflict (user_id) do update set lat = coalesce($2, sos.lat), lng = coalesce($3, sos.lng)
         returning xmax = 0",
    )
    .bind(me)
    .bind(at.map(|p| p.0))
    .bind(at.map(|p| p.1))
    .fetch_one(&app.db)
    .await?;
    if fresh {
        let name = crate::auth::load_me(&app, me).await?.name;
        for g in my_groups(&app, me).await? {
            post_message(&app, g, me, MessageKind::Sos, "Butuh bantuan!", at).await?;
            app.hub.send_group(
                g,
                &ServerMsg::Sos {
                    group: g,
                    user: me,
                    name: name.clone(),
                    lat: at.map(|p| p.0),
                    lng: at.map(|p| p.1),
                    at: now_ms(),
                },
            );
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn sos_end(State(app): State<App>, User(me): User) -> Result<StatusCode> {
    let n = sqlx::query("delete from sos where user_id = $1")
        .bind(me)
        .execute(&app.db)
        .await?;
    if n.rows_affected() > 0 {
        for g in my_groups(&app, me).await? {
            system_message(&app, g, me, "sudah aman").await?;
            app.hub
                .send_group(g, &ServerMsg::SosEnd { group: g, user: me });
        }
    }
    Ok(StatusCode::NO_CONTENT)
}
