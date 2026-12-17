//! Runs the real server against Postgres. Needs TEST_DATABASE_URL; skipped
//! without it. Uses its own schema, recreated on every run.

#[path = "support/phone.rs"]
mod phone;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use base64::{Engine, prelude::BASE64_STANDARD as B64};
use futures_util::{SinkExt, StreamExt};
use moto_server::{App, attest::sha256_hex, open_db, router, state};
use moto_shared::{api::*, trust::*, ws::*};
use phone::{Phone, recording};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::Connection;
use std::{path::Path, time::Duration};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tower::ServiceExt;

struct Api {
    app: Router,
    state: App,
    phone: Phone,
}

impl Api {
    async fn raw(
        &self,
        method: &str,
        path: &str,
        token: &str,
        sig: Option<String>,
        body: Vec<u8>,
    ) -> (StatusCode, Vec<u8>) {
        let mut r = Request::builder()
            .method(method)
            .uri(format!("/api{path}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"));
        if let Some(s) = sig {
            r = r.header("x-moto-sig", s);
        }
        let res = self
            .app
            .clone()
            .oneshot(r.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let code = res.status();
        (
            code,
            to_bytes(res.into_body(), 10 << 20).await.unwrap().to_vec(),
        )
    }
    async fn status(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: impl Serialize,
    ) -> StatusCode {
        self.raw(
            method,
            path,
            token,
            None,
            serde_json::to_vec(&body).unwrap(),
        )
        .await
        .0
    }
    async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: impl Serialize,
    ) -> T {
        let (code, b) = self
            .raw(
                method,
                path,
                token,
                None,
                serde_json::to_vec(&body).unwrap(),
            )
            .await;
        assert!(
            code.is_success(),
            "{method} {path}: {code} {}",
            String::from_utf8_lossy(&b)
        );
        serde_json::from_slice(&b).unwrap()
    }
    async fn user(&self, name: &str) -> Session {
        self.call(
            "POST",
            "/auth/signup",
            "",
            SignUp {
                name: name.into(),
                username: name.to_lowercase(),
                email: format!("{name}@example.com"),
                password: "rahasia123".into(),
            },
        )
        .await
    }
    /// Enrols this user's phone; `genuine` false means an unlocked bootloader.
    async fn device(&self, token: &str, genuine: bool) -> (DeviceStatus, phone::Key) {
        let c: Challenge = self.call("POST", "/devices/challenge", token, ()).await;
        let state = phone::State {
            locked: genuine,
            ..Default::default()
        };
        let (chain, key) = self
            .phone
            .enroll(&hex::decode(&c.challenge).unwrap(), &state);
        let chain = chain.iter().map(|d| B64.encode(d)).collect();
        let d = self
            .call(
                "POST",
                "/devices",
                token,
                Enroll {
                    challenge_id: c.id,
                    model: "Test".into(),
                    chain,
                },
            )
            .await;
        (d, key)
    }
    /// Uploads `samples` in batches, shifting the ride's start into the past so
    /// the server clock agrees with the recording.
    async fn ride(
        &self,
        token: &str,
        dev: &(DeviceStatus, phone::Key),
        samples: &[Sample],
    ) -> Ride {
        let r: RideStarted = self
            .call(
                "POST",
                "/rides",
                token,
                StartRide {
                    device: Some(dev.0.id),
                    bike: None,
                },
            )
            .await;
        let secs = (samples.last().unwrap().e - samples[0].e) / 1000 + 5;
        sqlx::query("update rides set started_at = to_timestamp($2::float8 / 1000), seed = seed where id = $1")
            .bind(r.id)
            .bind((moto_server::now_ms() - secs * 1000) as f64)
            .execute(&self.state.db)
            .await
            .unwrap();
        let mut prev = r.seed;
        let mut n = 0;
        for c in samples.chunks(100) {
            let body = serde_json::to_vec(&RideBatch {
                ride: r.id,
                seq: n,
                prev,
                samples: c.to_vec(),
            })
            .unwrap();
            let sig = B64.encode(dev.1.sign(&body));
            prev = sha256_hex(&body);
            for _ in 0..2 {
                // The second call is a retry and must be harmless.
                let (code, b) = self
                    .raw(
                        "POST",
                        &format!("/rides/{}/batches", r.id),
                        token,
                        Some(sig.clone()),
                        body.clone(),
                    )
                    .await;
                assert_eq!(
                    code,
                    StatusCode::NO_CONTENT,
                    "{}",
                    String::from_utf8_lossy(&b)
                );
            }
            n += 1;
        }
        self.call(
            "POST",
            &format!("/rides/{}/finish", r.id),
            token,
            FinishRide { batches: n },
        )
        .await
    }
    async fn hof(&self, token: &str, board: &str, period: &str) -> Hof {
        self.call(
            "GET",
            &format!("/hof?board={board}&period={period}"),
            token,
            (),
        )
        .await
    }
}

/// Straight lines instead of roads, and no roads at all south of 8 degrees.
async fn fake_maps() -> String {
    use axum::{Json, http::StatusCode as S, routing::post};
    use serde_json::{Value, json};
    async fn route(Json(q): Json<Value>) -> (S, Json<Value>) {
        let at = |v: &Value| (v["lat"].as_f64().unwrap(), v["lon"].as_f64().unwrap());
        let p: Vec<_> = q["locations"].as_array().unwrap().iter().map(at).collect();
        assert_eq!(q["costing_options"]["motorcycle"]["exclude_tolls"], true);
        if p.iter().any(|p| p.0 < -8.0) {
            return (S::BAD_REQUEST, Json(json!({"error_code": 171})));
        }
        let legs: Vec<_> = p
            .windows(2)
            .map(|w| {
                json!({"shape": moto_shared::route::encode(w), "maneuvers": [
                    {"type": 1, "street_names": ["Jalan Raya"], "length": 10.0, "time": 900.0, "begin_shape_index": 0},
                    {"type": 4, "length": 0.0, "time": 0.0, "begin_shape_index": 1}]})
            })
            .collect();
        (S::OK, Json(json!({"trip": {"legs": legs}})))
    }
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, Router::new().route("/route", post(route))).await });
    url
}

async fn setup(schema: &str) -> Option<Api> {
    let url = std::env::var("TEST_DATABASE_URL").ok()?;
    let mut c = sqlx::PgConnection::connect(&url).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "drop schema if exists {schema} cascade"
    )))
    .execute(&mut c)
    .await
    .unwrap();
    let db = open_db(&url, schema).await.unwrap();
    let (phone, policy) = Phone::new();
    let mut state = state(db, policy).await.unwrap();
    std::sync::Arc::get_mut(&mut state).unwrap().maps.url = fake_maps().await;
    Some(Api {
        app: router(state.clone(), Path::new(".")),
        state,
        phone,
    })
}

#[tokio::test]
async fn rides_and_hall_of_fame() {
    let Some(api) = setup("moto_test_rides").await else {
        return;
    };
    let (a, b) = (api.user("Andi").await, api.user("Budi").await);
    let bikes: Vec<Bike> = api
        .call(
            "POST",
            "/bikes",
            &a.token,
            BikeSpec {
                brand: "yamaha".into(),
                model: "NMAX 155".into(),
                odometer_km: 100,
                ..Default::default()
            },
        )
        .await;
    assert!(bikes[0].spec.main);
    let dev_a = api.device(&a.token, true).await;
    let dev_b = api.device(&b.token, false).await;
    assert!(dev_a.0.trusted, "{:?}", dev_a.0.problem);
    assert!(!dev_b.0.trusted);

    let g: Group = api
        .call(
            "POST",
            "/groups",
            &a.token,
            NewGroup {
                name: "Touring Puncak".into(),
            },
        )
        .await;

    // Genuine phone, genuine ride.
    let ride = recording(5);
    let r = api.ride(&a.token, &dev_a, &ride).await;
    assert_eq!((r.verdict, &r.reasons[..]), (Verdict::Verified, &[][..]));
    assert!((7.5..9.5).contains(&r.distance_km), "{}", r.distance_km);

    // The same recording again is a replay.
    let mut again = ride.clone();
    let shift = recording(5)[0].t - again[0].t;
    again.iter_mut().for_each(|s| s.t += shift);
    let r2 = api.ride(&a.token, &dev_a, &again).await;
    assert!(r2.reasons.contains(&Reason::Replay), "{:?}", r2.reasons);

    // Fake GPS app running during the ride.
    let mut fake = recording(6);
    fake.iter_mut().for_each(|s| s.mock = true);
    assert_eq!(
        api.ride(&a.token, &dev_a, &fake).await.verdict,
        Verdict::Rejected
    );

    // Phone that cannot prove itself: kept in history, not ranked.
    let r3 = api.ride(&b.token, &dev_b, &recording(7)).await;
    assert_eq!(
        (r3.verdict, &r3.reasons[..]),
        (Verdict::Unranked, &[Reason::DeviceUntrusted][..])
    );

    for period in ["month", "year", "all"] {
        let hof = api.hof(&b.token, "distance", period).await;
        assert_eq!(hof.rows.len(), 1);
        assert_eq!(
            (hof.rows[0].id, hof.rows[0].rank, hof.rows[0].me),
            (a.user.id, 1, false)
        );
        assert!((hof.rows[0].value - r.distance_km).abs() < 0.001);
    }
    assert_eq!(api.hof(&a.token, "days", "all").await.rows[0].value, 1.0);
    assert_eq!(api.hof(&a.token, "longest", "all").await.rows.len(), 1);
    // The recording started before the group existed on the shifted clock.
    sqlx::query("update members set joined_at = now() - interval '1 day'")
        .execute(&api.state.db)
        .await
        .unwrap();
    let groups = api.hof(&a.token, "groups", "month").await;
    assert_eq!((groups.rows[0].id, groups.rows[0].me), (g.id, true));

    // Last month's champion.
    sqlx::query(
        "update rides set started_at = started_at - interval '1 month' where verdict = 'verified'",
    )
    .execute(&api.state.db)
    .await
    .unwrap();
    let hof = api.hof(&a.token, "distance", "month").await;
    assert!(hof.rows.is_empty());
    assert_eq!(
        (hof.champions.len(), hof.champions[0].name.as_str()),
        (1, "Andi")
    );

    let _: Me = api
        .call(
            "PATCH",
            "/me",
            &a.token,
            MePatch {
                hof_hidden: Some(true),
                ..Default::default()
            },
        )
        .await;
    let hof = api.hof(&a.token, "distance", "all").await;
    assert!(hof.rows.is_empty() && hof.champions.is_empty());

    // Odometer follows accepted rides only.
    let bikes: Vec<Bike> = api.call("GET", "/bikes", &a.token, ()).await;
    assert_eq!(
        bikes[0].spec.odometer_km,
        100 + r.distance_km.round() as i32
    );

    let t: RideTrack = api
        .call("GET", &format!("/rides/{}", r.id), &a.token, ())
        .await;
    assert_eq!(t.line.len(), 600);
    assert_eq!(
        api.status("GET", &format!("/rides/{}", r.id), &b.token, ())
            .await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn tampered_uploads_are_refused() {
    let Some(api) = setup("moto_test_tamper").await else {
        return;
    };
    let a = api.user("Andi").await;
    let dev = api.device(&a.token, true).await;
    let other = api.device(&a.token, true).await;
    let r: RideStarted = api
        .call(
            "POST",
            "/rides",
            &a.token,
            StartRide {
                device: Some(dev.0.id),
                bike: None,
            },
        )
        .await;
    let path = format!("/rides/{}/batches", r.id);
    let samples = recording(8)[..50].to_vec();
    let batch = |seq, prev: &str| {
        serde_json::to_vec(&RideBatch {
            ride: r.id,
            seq,
            prev: prev.into(),
            samples: samples.clone(),
        })
        .unwrap()
    };
    let good = batch(0, &r.seed);
    let sig = |b: &[u8]| Some(B64.encode(dev.1.sign(b)));

    let mut edited = good.clone();
    let i = edited.windows(7).position(|w| w == b"\"spd\":1").unwrap() + 6;
    edited[i] = b'9';
    for (body, s, want) in [
        (good.clone(), None, 400),                                  // unsigned
        (good.clone(), Some(B64.encode(other.1.sign(&good))), 400), // wrong phone
        (edited, sig(&good), 400),                                  // edited after signing
        (batch(1, &r.seed), sig(&batch(1, &r.seed)), 409),          // skipped a batch
        (batch(0, "beef"), sig(&batch(0, "beef")), 409),            // wrong seed
        (good.clone(), sig(&good), 204),
    ] {
        assert_eq!(
            api.raw("POST", &path, &a.token, s, body).await.0.as_u16(),
            want
        );
    }
    // The phone says it sent three batches, one arrived.
    let r: Ride = api
        .call(
            "POST",
            &format!("/rides/{}/finish", r.id),
            &a.token,
            FinishRide { batches: 3 },
        )
        .await;
    assert!(r.reasons.contains(&Reason::BrokenChain));
}

#[tokio::test]
async fn accounts() {
    let Some(api) = setup("moto_test_accounts").await else {
        return;
    };
    let a = api.user("Andi").await;
    let b = api.user("Budi").await;
    let dup = SignUp {
        name: "X".into(),
        username: "andi".into(),
        email: "x@example.com".into(),
        password: "rahasia123".into(),
    };
    assert_eq!(
        api.status("POST", "/auth/signup", "", dup).await,
        StatusCode::BAD_REQUEST
    );
    let login = |l: &str, p: &str| SignIn {
        login: l.into(),
        password: p.into(),
    };
    let _: Session = api
        .call(
            "POST",
            "/auth/signin",
            "",
            login("ANDI@example.com", "rahasia123"),
        )
        .await;
    let _: Session = api
        .call("POST", "/auth/signin", "", login("@andi", "rahasia123"))
        .await;
    assert_eq!(
        api.status("GET", "/groups", "nope", ()).await,
        StatusCode::UNAUTHORIZED
    );

    // v1 accounts keep working with their bcrypt hash.
    sqlx::query("update users set password_hash = $2 where id = $1")
        .bind(b.user.id)
        .bind(bcrypt::hash("lama12345", 4).unwrap())
        .execute(&api.state.db)
        .await
        .unwrap();
    let _: Session = api
        .call("POST", "/auth/signin", "", login("budi", "lama12345"))
        .await;

    // Changing the password ends other sessions.
    let s: Session = api
        .call(
            "POST",
            "/me/password",
            &a.token,
            PasswordChange {
                old: "rahasia123".into(),
                new: "baru12345".into(),
            },
        )
        .await;
    assert_eq!(
        api.status("GET", "/me", &a.token, ()).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(api.status("GET", "/me", &s.token, ()).await, StatusCode::OK);

    for _ in 0..8 {
        assert_eq!(
            api.status("POST", "/auth/signin", "", login("budi", "salah"))
                .await,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        api.status("POST", "/auth/signin", "", login("budi", "lama12345"))
            .await,
        StatusCode::TOO_MANY_REQUESTS
    );

    assert_eq!(
        api.status(
            "DELETE",
            "/me",
            &s.token,
            DeleteAccount {
                password: "x".into()
            }
        )
        .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api.status(
            "DELETE",
            "/me",
            &s.token,
            DeleteAccount {
                password: "baru12345".into()
            }
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        api.status("GET", "/me", &s.token, ()).await,
        StatusCode::UNAUTHORIZED
    );
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn next(ws: &mut Ws) -> Option<Message> {
    tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .ok()?
        .map(|m| m.unwrap())
}
async fn until(ws: &mut Ws, f: impl Fn(&ServerMsg) -> bool) -> ServerMsg {
    while let Some(m) = next(ws).await {
        if let Message::Text(t) = m {
            let m: ServerMsg = serde_json::from_str(&t).unwrap();
            if f(&m) {
                return m;
            }
        }
    }
    panic!("message did not arrive");
}
async fn say(ws: &mut Ws, m: ClientMsg) {
    ws.send(Message::text(serde_json::to_string(&m).unwrap()))
        .await
        .unwrap();
}
async fn open(addr: &str, token: &str, dev: Option<&(DeviceStatus, phone::Key)>) -> Ws {
    let (mut ws, _) = connect_async(format!("ws://{addr}/ws")).await.unwrap();
    let ServerMsg::Hello { nonce } = until(&mut ws, |_| true).await else {
        panic!()
    };
    say(
        &mut ws,
        ClientMsg::Auth {
            token: token.into(),
            kind: if dev.is_some() {
                ClientKind::Device
            } else {
                ClientKind::Ui
            },
            device: dev.map(|d| d.0.id),
            sig: dev.map(|d| B64.encode(d.1.sign(nonce.as_bytes()))),
        },
    )
    .await;
    ws
}

#[tokio::test]
async fn group_map_chat_voice_and_sos() {
    let Some(api) = setup("moto_test_live").await else {
        return;
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = api.app.clone();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let (a, b, c) = (
        api.user("Andi").await,
        api.user("Budi").await,
        api.user("Cici").await,
    );
    let g: Group = api
        .call(
            "POST",
            "/groups",
            &a.token,
            NewGroup {
                name: "  Touring   Puncak ".into(),
            },
        )
        .await;
    assert_eq!(g.name, "Touring Puncak");
    assert_eq!(
        api.status(
            "POST",
            "/groups/join",
            &b.token,
            JoinGroup {
                code: "ZZZZZZ".into()
            }
        )
        .await,
        StatusCode::BAD_REQUEST
    );
    let g: Group = api
        .call(
            "POST",
            "/groups/join",
            &b.token,
            JoinGroup {
                code: format!(" {}-", g.code.to_lowercase()),
            },
        )
        .await;
    assert_eq!(g.members.len(), 2);

    let dev = api.device(&a.token, true).await;
    let mut wa = open(&addr, &a.token, Some(&dev)).await;
    let mut wb = open(&addr, &b.token, None).await;
    let mut wc = open(&addr, &c.token, None).await;
    for w in [&mut wa, &mut wb, &mut wc] {
        until(w, |m| matches!(m, ServerMsg::Ready { .. })).await;
    }

    // Live map. Positions from a browser are shown but never marked verified.
    let pos = LivePos {
        lat: -6.6,
        lng: 106.9,
        speed_kmh: 60.0,
        battery: Some(80),
        ..Default::default()
    };
    say(&mut wa, ClientMsg::Pos(pos.clone())).await;
    let ServerMsg::Pos(p) = until(&mut wb, |m| matches!(m, ServerMsg::Pos(_))).await else {
        unreachable!()
    };
    assert!(p.user == a.user.id && p.verified && p.pos == pos);
    say(&mut wb, ClientMsg::Pos(pos.clone())).await;
    let ServerMsg::Pos(p) = until(
        &mut wa,
        |m| matches!(m, ServerMsg::Pos(p) if p.user == b.user.id),
    )
    .await
    else {
        unreachable!()
    };
    assert!(!p.verified);

    // Chat and unread counter.
    let msgs = format!("/groups/{}/messages", g.id);
    let hi = NewMessage {
        kind: MessageKind::Text,
        body: "Gas!".into(),
        lat: None,
        lng: None,
    };
    let _: ChatMessage = api.call("POST", &msgs, &a.token, &hi).await;
    until(
        &mut wb,
        |m| matches!(m, ServerMsg::Chat(c) if c.body == "Gas!"),
    )
    .await;
    let gs: Vec<Group> = api.call("GET", "/groups", &b.token, ()).await;
    assert_eq!(gs[0].unread, 1);
    api.status("POST", &format!("/groups/{}/read", g.id), &b.token, ())
        .await;
    let gs: Vec<Group> = api.call("GET", "/groups", &b.token, ()).await;
    assert_eq!(gs[0].unread, 0);
    assert!(gs[0].members.iter().any(|m| m.last.is_some()));
    api.status("POST", "/me/hide", &a.token, ()).await;
    let gs: Vec<Group> = api.call("GET", "/groups", &b.token, ()).await;
    let shown = |u| gs[0].members.iter().any(|m| m.id == u && m.last.is_some());
    assert!(!shown(a.user.id) && shown(b.user.id));
    // Outsiders see nothing, and nobody can forge a system message.
    assert_eq!(
        api.status("GET", &msgs, &c.token, ()).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.status("POST", &msgs, &c.token, &hi).await,
        StatusCode::NOT_FOUND
    );
    let forged = NewMessage {
        kind: MessageKind::Sos,
        ..hi.clone()
    };
    assert_eq!(
        api.status("POST", &msgs, &a.token, forged).await,
        StatusCode::FORBIDDEN
    );

    // Intercom.
    say(&mut wa, ClientMsg::VoiceJoin { group: g.id }).await;
    say(&mut wb, ClientMsg::VoiceJoin { group: g.id }).await;
    say(&mut wc, ClientMsg::VoiceJoin { group: g.id }).await;
    until(
        &mut wa,
        |m| matches!(m, ServerMsg::Voice { peers, .. } if peers.len() == 2),
    )
    .await;
    wa.send(Message::binary(
        [&9u16.to_le_bytes()[..], b"opusdata"].concat(),
    ))
    .await
    .unwrap();
    let heard = loop {
        if let Message::Binary(b) = next(&mut wb).await.expect("voice frame") {
            break b;
        }
    };
    assert_eq!(
        parse_voice_down(&heard),
        Some((a.user.id, 9, &b"opusdata"[..]))
    );

    // SOS reaches the group only.
    assert_eq!(
        api.status(
            "POST",
            "/sos",
            &a.token,
            SosBody {
                lat: Some(-6.6),
                lng: Some(106.9)
            }
        )
        .await,
        StatusCode::NO_CONTENT
    );
    until(
        &mut wb,
        |m| matches!(m, ServerMsg::Sos { user, .. } if *user == a.user.id),
    )
    .await;
    assert_eq!(
        api.status("DELETE", "/sos", &a.token, ()).await,
        StatusCode::NO_CONTENT
    );
    until(&mut wb, |m| matches!(m, ServerMsg::SosEnd { .. })).await;
    assert!(
        next(&mut wc).await.is_none(),
        "an outsider received something"
    );

    // Destination: only a missing field leaves it alone.
    let gp = format!("/groups/{}", g.id);
    let dest = Place {
        name: "Puncak Pass".into(),
        lat: -6.7,
        lng: 106.99,
    };
    let g2: Group = api
        .call(
            "PATCH",
            &gp,
            &b.token,
            GroupPatch {
                destination: Some(Some(dest.clone())),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(g2.destination, Some(dest.clone()));
    let g2: Group = api
        .call(
            "PATCH",
            &gp,
            &b.token,
            GroupPatch {
                sharing: Some(false),
                ..Default::default()
            },
        )
        .await;
    assert!(g2.destination == Some(dest) && !g2.sharing);
    let seen: Group = api.call("GET", &gp, &a.token, ()).await;
    assert!(
        seen.members
            .iter()
            .find(|m| m.id == b.user.id)
            .unwrap()
            .last
            .is_none()
    );
    assert_eq!(
        api.status(
            "PATCH",
            &gp,
            &b.token,
            GroupPatch {
                name: Some("X".into()),
                ..Default::default()
            }
        )
        .await,
        StatusCode::FORBIDDEN
    );

    // The owner leaves, the group passes on, then disappears.
    assert_eq!(
        api.status("DELETE", &gp, &a.token, ()).await,
        StatusCode::NO_CONTENT
    );
    let g3: Group = api.call("GET", &gp, &b.token, ()).await;
    assert_eq!(g3.owner, b.user.id);
    assert_eq!(
        api.status("DELETE", &gp, &b.token, ()).await,
        StatusCode::NO_CONTENT
    );
    let n: i64 = sqlx::query_scalar("select count(*) from groups")
        .fetch_one(&api.state.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn garage_log_and_photos() {
    let Some(api) = setup("moto_test_garage").await else {
        return;
    };
    let (a, b) = (api.user("Andi").await, api.user("Budi").await);
    let spec = BikeSpec {
        brand: "honda".into(),
        model: "CB150R".into(),
        odometer_km: 9000,
        ..Default::default()
    };
    let bikes: Vec<Bike> = api.call("POST", "/bikes", &a.token, &spec).await;
    let id = bikes[0].id;

    // Photos: the first becomes the cover, strangers cannot touch them.
    let photos = format!("/bikes/{id}/photos");
    let jpeg = |n: u8| vec![0xff, 0xd8, 0xff, 0xe0, n];
    let add = |t: String, body: Vec<u8>| {
        let (api, photos) = (&api, &photos);
        async move { api.raw("POST", photos, &t, None, body).await }
    };
    assert_eq!(add(b.token.clone(), jpeg(1)).await.0, StatusCode::NOT_FOUND);
    let html = b"<script>alert(1)</script>".to_vec();
    assert_eq!(add(a.token.clone(), html).await.0, StatusCode::BAD_REQUEST);
    for n in 1..=8 {
        assert_eq!(add(a.token.clone(), jpeg(n)).await.0, StatusCode::OK);
    }
    assert_eq!(
        add(a.token.clone(), jpeg(9)).await.0,
        StatusCode::BAD_REQUEST
    );
    let list: Vec<Bike> = api.call("GET", "/bikes", &a.token, ()).await;
    let p = list[0].photos.clone();
    assert_eq!(p.len(), 8);
    let (code, body) = api
        .raw("GET", &format!("/photos/{}", p[0]), "", None, vec![])
        .await;
    assert_eq!((code, body), (StatusCode::OK, jpeg(1)));
    let l: Vec<Bike> = api
        .call("POST", &format!("{photos}/{}/cover", p[3]), &a.token, ())
        .await;
    assert_eq!(l[0].photos[0], p[3]);
    let l: Vec<Bike> = api
        .call("DELETE", &format!("{photos}/{}", p[3]), &a.token, ())
        .await;
    assert_eq!(l[0].photos, [&p[..3], &p[4..]].concat());

    // Group members see the cover.
    let g: Group = api
        .call("POST", "/groups", &a.token, NewGroup { name: "G".into() })
        .await;
    assert_eq!(g.members[0].bike_photo, Some(p[0]));

    // The service log drives the oil reminder.
    let log = format!("/bikes/{id}/log");
    let entry = |part: &str, km, day: &str| LogSpec {
        kind: LogKind::Service,
        part: part.into(),
        title: None,
        note: None,
        link: None,
        cost: Some(65_000),
        km: Some(km),
        day: day.into(),
    };
    let e: Vec<LogEntry> = api
        .call("POST", &log, &a.token, entry("oil", 9200, "2026-12-01"))
        .await;
    assert_eq!(e[0].spec.day, "2026-12-01");
    let e: Vec<LogEntry> = api
        .call("POST", &log, &a.token, entry("chain", 9100, "2026-12-10"))
        .await;
    assert_eq!(e[0].spec.part, "chain", "newest first");
    let l: Vec<Bike> = api.call("GET", "/bikes", &a.token, ()).await;
    assert_eq!(
        (
            l[0].spec.oil_km,
            l[0].spec.oil_every_km,
            l[0].spec.odometer_km
        ),
        (Some(9200), Some(2500), 9200)
    );
    let bad = LogSpec {
        link: Some("javascript:alert(1)".into()),
        ..entry("chain", 1, "2026-12-10")
    };
    assert_eq!(
        api.status("POST", &log, &a.token, &bad).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api.status("POST", &log, &a.token, entry("oil", 1, "kemarin"))
            .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api.status("GET", &log, &b.token, ()).await,
        StatusCode::NOT_FOUND
    );
    let e: Vec<LogEntry> = api
        .call("DELETE", &format!("{log}/{}", e[0].id), &a.token, ())
        .await;
    assert_eq!(e.len(), 1);
}

#[tokio::test]
async fn routes_and_plans() {
    use moto_shared::route::*;
    let Some(api) = setup("moto_test_routes").await else {
        return;
    };
    let (a, b) = (api.user("Andi").await, api.user("Budi").await);
    let place = |name: &str, lat, lng| Place {
        name: name.into(),
        lat,
        lng,
    };
    let q = |points: &[(f64, f64)]| RouteQuery {
        points: points.to_vec(),
    };
    let r: Route = api
        .call(
            "POST",
            "/route",
            &a.token,
            q(&[(-6.2, 106.8), (-6.4, 106.8), (-6.6, 106.8)]),
        )
        .await;
    assert_eq!((r.km, r.secs, r.legs.len()), (20.0, 1800.0, 2));
    assert_eq!(decode(&r.line).len(), 3);
    for bad in [
        q(&[(-6.2, 106.8)]),
        q(&[(-6.2, 106.8), (-9.0, 106.8)]),
        q(&[(-6.2, 106.8), (95.0, 106.8)]),
        q(&[(-6.2, 106.8); 13]),
    ] {
        assert_eq!(
            api.status("POST", "/route", &a.token, bad).await,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        api.status("POST", "/route", "", q(&[(-6.2, 106.8), (-6.3, 106.8)]))
            .await,
        StatusCode::UNAUTHORIZED
    );

    let plan = NewPlan {
        name: "Sunmori Puncak".into(),
        stops: vec![
            place("SPBU Ciawi", -6.65, 106.85),
            place("Warpat", -6.7, 106.99),
        ],
    };
    let p: Plan = api.call("POST", "/plans", &a.token, &plan).await;
    let all: Vec<Plan> = api.call("GET", "/plans", &a.token, ()).await;
    assert_eq!(all, std::slice::from_ref(&p));
    let none: Vec<Plan> = api.call("GET", "/plans", &b.token, ()).await;
    assert!(none.is_empty());
    let path = format!("/plans/{}", p.id);
    assert_eq!(
        api.status("DELETE", &path, &b.token, ()).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.status("DELETE", &path, &a.token, ()).await,
        StatusCode::NO_CONTENT
    );

    // Shared with a group it also sets the destination.
    let g: Group = api
        .call("POST", "/groups", &a.token, NewGroup { name: "G".into() })
        .await;
    let path = format!("/groups/{}/plan", g.id);
    assert_eq!(
        api.status("PUT", &path, &b.token, &plan).await,
        StatusCode::NOT_FOUND
    );
    let g: Group = api.call("PUT", &path, &a.token, &plan).await;
    assert_eq!(g.destination.unwrap().name, "Warpat");
    assert_eq!(g.plan.unwrap().stops.len(), 2);
    // An older app that only knows destinations replaces the route.
    let patch = GroupPatch {
        destination: Some(Some(place("Alun-alun", -6.6, 106.8))),
        ..Default::default()
    };
    let g: Group = api
        .call("PATCH", &format!("/groups/{}", g.id), &a.token, patch)
        .await;
    assert!(g.plan.is_none() && g.destination.is_some());
}

#[tokio::test]
async fn heat_needs_three_riders() {
    let Some(api) = setup("moto_test_heat").await else {
        return;
    };
    let mut token = String::new();
    for (i, n) in ["Andi", "Budi", "Cici"].into_iter().enumerate() {
        let u = api.user(n).await;
        // Everyone rides road A, only two ride road B; one twice.
        for road in [0.0, 0.5, 0.5] {
            if road > 0.0 && i == 2 {
                continue;
            }
            sqlx::query(
                "with r as (insert into rides (user_id, seed, finished_at, verdict) values ($1, 'x', now(), 'verified') returning id)
                 insert into ride_points select id, 0, -6.5 + $2, 106.8, true from r",
            )
            .bind(u.user.id)
            .bind(road)
            .execute(&api.state.db)
            .await
            .unwrap();
        }
        token = u.token;
    }
    let cells: Vec<HeatCell> = api
        .call("GET", "/heat?s=-7&w=106&n=-5&e=107", &token, ())
        .await;
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].riders, cells[0].lat), (3, -6.5));
    assert_eq!(
        api.status("GET", "/heat?s=-11&w=95&n=6&e=141", &token, ())
            .await,
        StatusCode::BAD_REQUEST
    );
}
