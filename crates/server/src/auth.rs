use crate::{
    App,
    error::{Error, Result, bad, is_duplicate, unauthorized},
};
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};
use axum::{
    Json, Router,
    extract::{FromRequestParts, State},
    http::{HeaderMap, StatusCode, request::Parts},
    routing::{get, post},
};
use moto_shared::api::*;
use rand::Rng;
use ring::digest::{SHA256, digest};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub fn router() -> Router<App> {
    Router::new()
        .route("/auth/signup", post(signup))
        .route("/auth/signin", post(signin))
        .route("/auth/signout", post(signout))
        .route("/me", get(me).patch(patch_me).delete(delete_me))
        .route("/me/password", post(change_password))
        .route("/me/hide", post(hide))
}

/// Extractor: the signed-in user.
pub struct User(pub Uuid);

impl FromRequestParts<App> for User {
    type Rejection = Error;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let token = bearer(&parts.headers).ok_or_else(|| unauthorized("Silakan masuk dulu"))?;
        user_for_token(app, token)
            .await?
            .map(User)
            .ok_or_else(|| unauthorized("Sesi berakhir, silakan masuk lagi"))
    }
}

fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

fn token_hash(token: &str) -> Vec<u8> {
    digest(&SHA256, token.as_bytes()).as_ref().to_vec()
}

pub async fn user_for_token(app: &App, token: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "update sessions set seen_at = now()
         where token_hash = $1 and seen_at > now() - interval '90 days'
         returning user_id",
    )
    .bind(token_hash(token))
    .fetch_optional(&app.db)
    .await
}

async fn new_session(app: &App, user: Uuid) -> Result<Session> {
    let token = hex::encode(rand::rng().random::<[u8; 32]>());
    sqlx::query("insert into sessions (token_hash, user_id) values ($1, $2)")
        .bind(token_hash(&token))
        .bind(user)
        .execute(&app.db)
        .await?;
    Ok(Session {
        token,
        user: load_me(app, user).await?,
    })
}

pub async fn load_me(app: &App, user: Uuid) -> Result<Me> {
    let (id, name, username, email, hof_hidden, avatar, badge) = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            Option<String>,
            String,
            bool,
            Option<Uuid>,
            Option<String>,
        ),
    >(
        "select u.id, u.name, u.username, u.email, u.hof_hidden, a.id, u.badge
             from users u left join avatars a on a.user_id = u.id where u.id = $1",
    )
    .bind(user)
    .fetch_one(&app.db)
    .await?;
    Ok(Me {
        titles: crate::titles::of(app, id).await?,
        id,
        name,
        username,
        email,
        hof_hidden,
        avatar,
        badge: Badge::parse(badge.as_deref()),
    })
}

// ---- Passwords ----

async fn hash_password(pw: String) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(pw.as_bytes(), &SaltString::generate(&mut OsRng))
            .map(|h| h.to_string())
            .map_err(|e| anyhow::anyhow!("argon2: {e}").into())
    })
    .await?
}

/// Accounts carried over from v1 still have bcrypt hashes.
async fn verify_password(pw: String, hash: String) -> Result<bool> {
    Ok(tokio::task::spawn_blocking(move || {
        if hash.starts_with("$2") {
            return bcrypt::verify(&pw, &hash).unwrap_or(false);
        }
        PasswordHash::new(&hash)
            .is_ok_and(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
    })
    .await?)
}

fn check_password(pw: &str) -> Result<()> {
    if pw.chars().count() < 8 {
        return Err(bad("Password minimal 8 karakter"));
    }
    if pw.len() > 200 {
        return Err(bad("Password terlalu panjang"));
    }
    Ok(())
}

pub fn clean_name(raw: &str, what: &str, max: usize) -> Result<String> {
    let s = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    if s.is_empty() {
        return Err(bad(format!("{what} belum diisi")));
    }
    if s.chars().count() > max {
        return Err(bad(format!("{what} maksimal {max} karakter")));
    }
    Ok(s)
}

fn clean_username(raw: &str) -> Result<String> {
    let u = raw.trim().trim_start_matches('@').to_lowercase();
    let ok = (3..=20).contains(&u.len())
        && u.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if ok {
        Ok(u)
    } else {
        Err(bad(
            "Username 3 sampai 20 karakter: huruf, angka, garis bawah",
        ))
    }
}

// ---- Rate limiting ----

/// Failed sign-ins per account and per address.
#[derive(Default)]
pub struct Limiter(Mutex<HashMap<String, (u32, Instant)>>);

impl Limiter {
    const WINDOW: Duration = Duration::from_secs(15 * 60);

    pub fn check(&self, key: &str, max: u32) -> Result<()> {
        let mut m = self.0.lock().unwrap();
        m.retain(|_, (_, at)| at.elapsed() < Self::WINDOW);
        match m.get(key) {
            Some((n, _)) if *n >= max => Err(Error::Client(
                StatusCode::TOO_MANY_REQUESTS,
                "Terlalu banyak percobaan, tunggu 15 menit".into(),
            )),
            _ => Ok(()),
        }
    }
    pub fn hit(&self, key: &str) {
        self.0
            .lock()
            .unwrap()
            .entry(key.into())
            .or_insert((0, Instant::now()))
            .0 += 1;
    }
    pub fn clear(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }
}

/// Address reported by the Cloudflare tunnel, the only public way in.
fn client_ip(h: &HeaderMap) -> String {
    h.get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("local")
        .to_owned()
}

// ---- Handlers ----

async fn signup(
    State(app): State<App>,
    h: HeaderMap,
    Json(b): Json<SignUp>,
) -> Result<Json<Session>> {
    let ip = format!("signup:{}", client_ip(&h));
    // Generous: a whole group may sign up behind one Wi-Fi or carrier address.
    app.limiter.check(&ip, 40)?;
    let name = clean_name(&b.name, "Nama", 40)?;
    let username = clean_username(&b.username)?;
    let email = b.email.trim().to_lowercase();
    if email.len() > 200
        || !email
            .split_once('@')
            .is_some_and(|(a, d)| !a.is_empty() && d.contains('.'))
    {
        return Err(bad("Email tidak valid"));
    }
    check_password(&b.password)?;
    app.limiter.hit(&ip);
    let hash = hash_password(b.password).await?;
    let id: Uuid = sqlx::query_scalar(
        "insert into users (email, password_hash, name, username) values ($1,$2,$3,$4) returning id",
    )
    .bind(&email)
    .bind(hash)
    .bind(name)
    .bind(username)
    .fetch_one(&app.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            bad(if d.constraint().is_some_and(|c| c.contains("username")) {
                "Username sudah dipakai"
            } else {
                "Email sudah terdaftar, coba masuk"
            })
        }
        _ => e.into(),
    })?;
    Ok(Json(new_session(&app, id).await?))
}

async fn signin(
    State(app): State<App>,
    h: HeaderMap,
    Json(b): Json<SignIn>,
) -> Result<Json<Session>> {
    let login = b.login.trim().trim_start_matches('@').to_lowercase();
    let keys = [
        (format!("login:{login}"), 8),
        (format!("ip:{}", client_ip(&h)), 40),
    ];
    for (k, max) in &keys {
        app.limiter.check(k, *max)?;
    }
    let row: Option<(Uuid, String)> =
        sqlx::query_as("select id, password_hash from users where email = $1 or username = $1")
            .bind(&login)
            .fetch_optional(&app.db)
            .await?;
    if let Some((id, hash)) = row
        && verify_password(b.password, hash).await?
    {
        app.limiter.clear(&keys[0].0);
        return Ok(Json(new_session(&app, id).await?));
    }
    keys.iter().for_each(|(k, _)| app.limiter.hit(k));
    Err(unauthorized("Email/username atau password salah"))
}

async fn signout(State(app): State<App>, h: HeaderMap) -> Result<StatusCode> {
    if let Some(t) = bearer(&h) {
        let user =
            sqlx::query_scalar("delete from sessions where token_hash = $1 returning user_id")
                .bind(token_hash(t))
                .fetch_optional(&app.db)
                .await?;
        // Another phone still sharing shows up again with its next fix.
        if let Some(user) = user {
            app.hub.hide(user);
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// For phones that stopped sharing without signal and say so later.
async fn hide(State(app): State<App>, User(id): User) -> StatusCode {
    app.hub.hide(id);
    StatusCode::NO_CONTENT
}

async fn me(State(app): State<App>, User(id): User) -> Result<Json<Me>> {
    Ok(Json(load_me(&app, id).await?))
}

async fn patch_me(
    State(app): State<App>,
    User(id): User,
    Json(b): Json<MePatch>,
) -> Result<Json<Me>> {
    let name = b.name.map(|n| clean_name(&n, "Nama", 40)).transpose()?;
    let username = b.username.map(|u| clean_username(&u)).transpose()?;
    sqlx::query(
        "update users set name = coalesce($2, name), username = coalesce($3, username),
                hof_hidden = coalesce($4, hof_hidden) where id = $1",
    )
    .bind(id)
    .bind(name)
    .bind(username)
    .bind(b.hof_hidden)
    .execute(&app.db)
    .await
    .map_err(|e| {
        if is_duplicate(&e) {
            bad("Username sudah dipakai")
        } else {
            e.into()
        }
    })?;
    Ok(Json(load_me(&app, id).await?))
}

async fn require_password(app: &App, id: Uuid, pw: String) -> Result<()> {
    let key = format!("pw:{id}");
    app.limiter.check(&key, 8)?;
    let hash: String = sqlx::query_scalar("select password_hash from users where id = $1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    if verify_password(pw, hash).await? {
        return Ok(());
    }
    app.limiter.hit(&key);
    Err(bad("Password salah"))
}

/// Signs every other device out as well.
async fn change_password(
    State(app): State<App>,
    User(id): User,
    Json(b): Json<PasswordChange>,
) -> Result<Json<Session>> {
    check_password(&b.new)?;
    require_password(&app, id, b.old).await?;
    let hash = hash_password(b.new).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("update users set password_hash = $2 where id = $1")
        .bind(id)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    sqlx::query("delete from sessions where user_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.hub.disconnect(id);
    Ok(Json(new_session(&app, id).await?))
}

async fn delete_me(
    State(app): State<App>,
    User(id): User,
    Json(b): Json<DeleteAccount>,
) -> Result<StatusCode> {
    require_password(&app, id, b.password).await?;
    let groups: Vec<Uuid> = sqlx::query_scalar("select group_id from members where user_id = $1")
        .bind(id)
        .fetch_all(&app.db)
        .await?;
    for g in groups {
        crate::groups::remove_member(&app, g, id).await?;
    }
    sqlx::query("delete from users where id = $1")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.hub.disconnect(id);
    Ok(StatusCode::NO_CONTENT)
}
