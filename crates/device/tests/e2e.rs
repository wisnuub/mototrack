//! The whole phone side against the real server: enrolment, recording through
//! a dead zone, live position, and talking to each other. Needs
//! TEST_DATABASE_URL; skipped without it.

#[path = "../../server/tests/support/phone.rs"]
mod phone;

use base64::{Engine, prelude::BASE64_STANDARD as B64};
use moto::{Core, Event, Host, Sample, voice::Voice};
use moto_shared::{api::*, route::*, trust::Verdict};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::Connection;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::runtime::Runtime;

#[derive(Default)]
struct Fake {
    hardware: Option<Arc<phone::Phone>>,
    key: Mutex<Option<phone::Key>>,
    events: Mutex<Vec<Event>>,
}

impl Host for Fake {
    fn attest(&self, challenge: &[u8]) -> Option<Vec<String>> {
        let (chain, key) = self
            .hardware
            .as_ref()?
            .enroll(challenge, &Default::default());
        *self.key.lock().unwrap() = Some(key);
        Some(chain.iter().map(|c| B64.encode(c)).collect())
    }
    fn sign(&self, msg: &[u8]) -> Option<Vec<u8>> {
        self.key.lock().unwrap().as_ref().map(|k| k.sign(msg))
    }
    fn state(&self, _: &str) {}
    fn event(&self, e: &Event) {
        self.events.lock().unwrap().push(e.clone());
    }
}

struct Server {
    url: String,
    addr: std::net::SocketAddr,
    db: String,
    policy: moto_server::attest::Policy,
    rt: Option<Runtime>,
    /// Someone whose last position the server still holds when it is back up.
    lingering: Option<uuid::Uuid>,
}

const SCHEMA: &str = "moto_test_device";

impl Server {
    fn up(&mut self) {
        let rt = Runtime::new().unwrap();
        let policy = moto_server::attest::Policy {
            roots: self.policy.roots.clone(),
            app_certs: self.policy.app_certs.clone(),
        };
        self.addr = rt.block_on(async {
            let db = moto_server::open_db(&self.db, SCHEMA).await.unwrap();
            let mut app = moto_server::state(db, policy).await.unwrap();
            Arc::get_mut(&mut app).unwrap().maps.url = fake_maps().await;
            if let Some(u) = self.lingering {
                let p = moto_shared::ws::LivePos {
                    lat: -6.6,
                    lng: 106.8,
                    ..Default::default()
                };
                app.hub.update_pos(u, p, true, moto_server::now_ms());
            }
            let l = tokio::net::TcpListener::bind(self.addr).await.unwrap();
            let addr = l.local_addr().unwrap();
            tokio::spawn(
                async move { axum::serve(l, moto_server::router(app, Path::new("."))).await },
            );
            addr
        });
        self.url = format!("http://{}", self.addr);
        self.rt = Some(rt);
    }
    /// Every connection dies, like driving into a tunnel.
    fn down(&mut self) {
        self.rt
            .take()
            .unwrap()
            .shutdown_timeout(Duration::from_secs(2));
    }
    fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        token: &str,
        b: impl Serialize,
    ) -> T {
        let r = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}/api{path}", self.url))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(serde_json::to_vec(&b).unwrap())
            .unwrap();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .allow_non_standard_methods(true)
            .build()
            .into();
        let t = agent.run(r).unwrap().body_mut().read_to_string().unwrap();
        serde_json::from_str(&t).unwrap_or_else(|e| panic!("{path}: {e}: {t}"))
    }
    fn user(&self, name: &str) -> Session {
        let b = SignUp {
            name: name.into(),
            username: name.to_lowercase(),
            email: format!("{name}@example.com"),
            password: "rahasia123".into(),
        };
        self.call("POST", "/auth/signup", "", b)
    }
}

/// Answers every request with a straight line.
async fn fake_maps() -> String {
    use serde_json::{Value, json};
    let route = |axum::Json(q): axum::Json<Value>| async move {
        let at = |v: &Value| (v["lat"].as_f64().unwrap(), v["lon"].as_f64().unwrap());
        let p: Vec<_> = q["locations"].as_array().unwrap().iter().map(at).collect();
        axum::Json(json!({"trip": {"legs": [{
            "shape": moto_shared::route::encode(&p),
            "maneuvers": [
                {"type": 1, "street_names": ["Jalan Baru"], "length": 5.0, "time": 600.0, "begin_shape_index": 0},
                {"type": 4, "length": 0.0, "time": 0.0, "begin_shape_index": 1}]}]}}))
    };
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let app = axum::Router::new().route("/route", axum::routing::post(route));
    tokio::spawn(async move { axum::serve(l, app).await });
    url
}

fn state(c: &Core) -> serde_json::Value {
    serde_json::from_str(&c.state()).unwrap()
}

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(30), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("moto-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_day_out() {
    let Ok(db) = std::env::var("TEST_DATABASE_URL") else {
        return;
    };
    let sql = |q: &'static str| {
        Runtime::new().unwrap().block_on(async {
            let mut c = sqlx::PgConnection::connect(&db).await.unwrap();
            sqlx::query(q).execute(&mut c).await.unwrap();
        })
    };
    sql("drop schema if exists moto_test_device cascade");
    let (hardware, policy) = phone::Phone::new();
    let mut srv = Server {
        url: String::new(),
        addr: ([127, 0, 0, 1], 0).into(),
        db: db.clone(),
        policy,
        rt: None,
        lingering: None,
    };
    srv.up();
    let (a, b) = (srv.user("Andi"), srv.user("Budi"));
    let g: Group = srv.call(
        "POST",
        "/groups",
        &a.token,
        NewGroup {
            name: "Sunmori".into(),
        },
    );
    let _: Group = srv.call(
        "POST",
        "/groups/join",
        &b.token,
        JoinGroup {
            code: g.code.clone(),
        },
    );

    let ha = Arc::new(Fake {
        hardware: Some(Arc::new(hardware)),
        ..Default::default()
    });
    let hb = Arc::new(Fake::default());
    let (da, db_) = (dir("a"), dir("b"));
    let pa = Core::start(ha.clone(), da.clone(), &srv.url, "test");
    let pb = Core::start(hb.clone(), db_, &srv.url, "test");
    pa.session(&a.token);
    pb.session(&b.token);
    until("enrolment", || {
        !state(&pa)["device"].is_null() && !state(&pb)["device"].is_null()
    });
    assert_eq!(state(&pa)["device"]["trusted"], true);
    assert_eq!(state(&pb)["device"]["trusted"], false, "no secure hardware");
    assert_eq!(
        state(&pa)["active"],
        false,
        "no connection without a reason"
    );

    // Ride: first part online.
    pa.start_ride();
    pa.start_ride();
    until("ride start", || !state(&pa)["ride"].is_null());
    sql("update moto_test_device.rides set started_at = now() - interval '605 seconds'");
    let samples = phone::recording(21);
    for s in &samples[..200] {
        pa.fix(s.clone(), Some(70), false);
    }
    let pos = |srv: &Server| -> Option<moto_shared::ws::RiderPos> {
        let g: Group = srv.call("GET", &format!("/groups/{}", g.id), &b.token, ());
        g.members.into_iter().find(|m| m.id == a.user.id)?.last
    };
    until("live position", || {
        pos(&srv).is_some_and(|p| p.verified && p.pos.riding && p.pos.battery == Some(70))
    });

    // Intercom both ways. The burst above used up the server's rate limit.
    std::thread::sleep(Duration::from_secs(2));
    let room = g.id.to_string();
    pa.voice_join(&room);
    pb.voice_join(&room);
    until("voice", || {
        state(&pa)["voice"]["connected"] == true && state(&pb)["voice"]["connected"] == true
    });
    std::thread::sleep(Duration::from_millis(300));
    let tone = |i: usize| -> Vec<i16> {
        (0..960)
            .map(|k| (9000.0 * ((i * 960 + k) as f32 * 0.0576).sin()) as i16)
            .collect()
    };
    let mut loud = 0;
    for i in 0..100 {
        pa.mic(&tone(i));
        let mut out = [0i16; 960];
        pb.speaker(&mut out);
        loud += out.iter().any(|x| x.abs() > 3000) as u32;
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(loud > 60, "heard {loud} of 100 frames");
    assert_eq!(state(&pb)["voice"]["talking"][0], a.user.id.to_string());
    pb.voice_leave();
    pa.voice_leave();

    // Chat reaches the other phone as a notification.
    let msg = NewMessage {
        kind: moto_shared::ws::MessageKind::Text,
        body: "Berhenti di SPBU".into(),
        lat: None,
        lng: None,
    };
    let _: serde_json::Value =
        srv.call("POST", &format!("/groups/{}/messages", g.id), &b.token, msg);
    until("chat", || {
        ha.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Event::Chat { name, .. } if name == "Budi"))
    });

    // Dead zone, then the app crashes and comes back, still without signal.
    srv.down();
    for s in &samples[200..390] {
        pa.fix(s.clone(), None, false);
    }
    // The crashed Core lives on in this process, so the server moves to where
    // it cannot find it.
    drop(pa);
    srv.addr = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap();
    srv.url = format!("http://{}", srv.addr);
    let pa = Core::start(ha.clone(), da.clone(), &srv.url, "test");
    assert!(
        state(&pa)["ride"]["km"].as_f64().unwrap() > 4.0,
        "ride resumed"
    );
    for s in &samples[390..] {
        pa.fix(s.clone(), None, false);
    }
    pa.stop_ride();
    assert_eq!(state(&pa)["uploading"], 1);
    // A new ride needs the server.
    pa.start_ride();
    until("no signal", || {
        ha.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Event::Toast { .. }))
    });
    assert!(state(&pa)["ride"].is_null());

    // The ride ended without signal: the group must not keep seeing its last
    // position once the phone is back.
    srv.lingering = Some(a.user.id);
    srv.up();
    until("hidden", || pos(&srv).is_none());
    until("upload", || state(&pa)["uploading"] == 0);
    let rides: Vec<Ride> = srv.call("GET", "/rides", &a.token, ());
    assert_eq!(rides.len(), 1);
    assert_eq!(
        (rides[0].verdict, &rides[0].reasons[..]),
        (Verdict::Verified, &[][..])
    );
    assert!(
        (7.5..9.5).contains(&rides[0].distance_km),
        "{}",
        rides[0].distance_km
    );
    assert!(
        std::fs::read_dir(da.join("rides"))
            .unwrap()
            .next()
            .is_none(),
        "cleaned up"
    );

    // Navigation without a ride: guided along, and around when leaving the
    // route, while the group sees nothing.
    let go = |lat: f64, lng: f64| {
        let t = ha.events.lock().unwrap().len() as i64;
        pa.fix(
            Sample {
                lat,
                lng,
                spd: 10.0,
                acc: 5.0,
                e: t,
                ..samples[0].clone()
            },
            None,
            false,
        )
    };
    let start = (-6.60, 106.80);
    let home = Place {
        name: "Rumah".into(),
        lat: -6.64,
        lng: 106.80,
    };
    let route: Route = srv.call(
        "POST",
        "/route",
        &a.token,
        RouteQuery {
            points: vec![start, (home.lat, home.lng)],
            live: false,
        },
    );
    pa.navigate(
        &serde_json::to_string(&Trip {
            route,
            stops: vec![home],
        })
        .unwrap(),
    );
    let first = state(&pa)["nav"]["id"].clone();
    assert_eq!(state(&pa)["active"], true);
    go(-6.61, 106.80);
    let g = state(&pa)["nav"]["guide"].clone();
    assert!((g["left_m"].as_f64().unwrap() - 3336.0).abs() < 20.0, "{g}");
    assert_eq!(state(&pa)["here"]["lat"], -6.61);
    assert!(pos(&srv).is_none(), "navigation alone is private");
    for _ in 0..6 {
        go(-6.61, 106.82);
    }
    until("new route", || state(&pa)["nav"]["id"] != first);
    let trip: Trip = serde_json::from_str(&pa.nav_trip()).unwrap();
    assert_eq!(decode(&trip.route.line)[0], (-6.61, 106.82));
    go(-6.64, 106.80);
    assert_eq!(state(&pa)["nav"]["guide"]["arrived"], true);
    let said: Vec<String> = ha
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            Event::Speak { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), 3, "{said:?}");
    assert_eq!(said[2], "Sampai di Rumah");
    pa.navigate("");
    assert_eq!(state(&pa)["active"], false);
    assert!(state(&pa)["here"].is_null());

    // Signing out forgets the account.
    pa.session("");
    assert!(state(&pa)["device"].is_null());
    let _ = Voice::default();
}
