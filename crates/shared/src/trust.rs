//! Decides whether a recorded ride really happened.
//!
//! A fake GPS app only controls the position stream. A real ride also leaves
//! traces in places such an app does not reach: the phone vibrates and rotates
//! with the bike, satellite signal strengths vary, the monotonic clock advances
//! at the same pace as GNSS time, and no two rides share identical coordinates.
//! Each check below compares the position stream with one of those traces.
//!
//! These checks trust that the samples were produced by our own unmodified app.
//! That part is covered by hardware key attestation on the server.

use crate::geo::{distance_m, turn_deg, valid_latlng};
use serde::{Deserialize, Serialize};

/// One GNSS fix plus what the motion sensors saw since the previous fix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// GNSS time, unix ms.
    pub t: i64,
    /// Monotonic clock (elapsedRealtime), ms.
    pub e: i64,
    pub lat: f64,
    pub lng: f64,
    #[serde(default)]
    pub alt: Option<f32>,
    /// Doppler speed, m/s.
    pub spd: f32,
    #[serde(default)]
    pub brg: Option<f32>,
    pub acc: f32,
    /// Satellites used in the fix.
    pub sats: u8,
    /// Mean and standard deviation of their signal strength, dB-Hz.
    pub cn0: f32,
    pub cn0_sd: f32,
    #[serde(default)]
    pub mock: bool,
    /// RMS linear acceleration, m/s^2. None when the phone has no accelerometer.
    #[serde(default)]
    pub vib: Option<f32>,
    /// Clockwise rotation around gravity, degrees. None without a gyroscope.
    #[serde(default)]
    pub yaw: Option<f32>,
}

/// Facts only the server knows.
#[derive(Debug, Clone, Copy)]
pub struct Context {
    /// When the ride was started, server clock, unix ms.
    pub server_start_ms: i64,
    /// Wall time between ride start and finish on the server clock.
    pub server_elapsed_ms: i64,
    /// Device key attested by secure hardware for our signed app.
    pub device_trusted: bool,
    /// Every batch was signed and the hash chain has no gaps.
    pub chain_intact: bool,
    /// Share of samples whose exact coordinates already exist in another ride.
    pub replay_ratio: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Counts towards the Hall of Fame.
    Verified,
    /// Nothing wrong, but not eligible (too short, or the device cannot prove itself).
    Unranked,
    /// Looks off. Kept in the rider's own history only.
    Suspicious,
    /// Clearly not a real ride.
    Rejected,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Unranked => "unranked",
            Self::Suspicious => "suspicious",
            Self::Rejected => "rejected",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "verified" => Self::Verified,
            "suspicious" => Self::Suspicious,
            "rejected" => Self::Rejected,
            _ => Self::Unranked,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Verified => "Terverifikasi",
            Self::Unranked => "Tidak masuk peringkat",
            Self::Suspicious => "Mencurigakan",
            Self::Rejected => "Ditolak",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    MockProvider,
    BrokenChain,
    TimeWarp,
    Teleport,
    NoVibration,
    Replay,
    NoRotation,
    NoSatellites,
    FlatSignal,
    SpeedMismatch,
    ImpossibleAcceleration,
    TooPerfect,
    NotAMotorcycle,
    TooManyGaps,
    DeviceUntrusted,
    TooShort,
}

impl Reason {
    pub fn severity(self) -> Verdict {
        use Reason::*;
        match self {
            MockProvider | BrokenChain | TimeWarp | Teleport | NoVibration | Replay => {
                Verdict::Rejected
            }
            NoRotation
            | NoSatellites
            | FlatSignal
            | SpeedMismatch
            | ImpossibleAcceleration
            | TooPerfect
            | NotAMotorcycle
            | TooManyGaps => Verdict::Suspicious,
            DeviceUntrusted | TooShort => Verdict::Unranked,
        }
    }

    pub fn label(self) -> &'static str {
        use Reason::*;
        match self {
            MockProvider => "Aplikasi lokasi palsu aktif saat ride",
            BrokenChain => "Data ride tidak utuh atau diubah",
            TimeWarp => "Waktu GPS tidak cocok dengan waktu sebenarnya",
            Teleport => "Posisi melompat terlalu jauh",
            NoVibration => "HP diam padahal GPS bergerak",
            Replay => "Rute sama persis dengan ride lain",
            NoRotation => "HP tidak ikut berbelok dengan rute",
            NoSatellites => "Sinyal satelit tidak terdeteksi",
            FlatSignal => "Pola sinyal satelit tidak wajar",
            SpeedMismatch => "Kecepatan tidak cocok dengan jarak",
            ImpossibleAcceleration => "Akselerasi tidak mungkin untuk motor",
            TooPerfect => "Data GPS terlalu sempurna",
            NotAMotorcycle => "Kecepatan di luar kemampuan motor di jalan raya",
            TooManyGaps => "Terlalu banyak bagian rute yang hilang",
            DeviceUntrusted => "Perangkat belum terverifikasi",
            TooShort => "Ride terlalu pendek (minimal 1 km)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub verdict: Verdict,
    pub reasons: Vec<Reason>,
    pub distance_m: f64,
    pub duration_ms: i64,
    pub moving_ms: i64,
    pub max_speed_kmh: f32,
    pub avg_speed_kmh: f32,
}

const MIN_DISTANCE_M: f64 = 1_000.0;
/// Fixes worse than this are ignored for distance.
const MAX_ACCURACY_M: f32 = 50.0;
/// Below this speed a fix is treated as standing still (GPS wanders).
const MOVING_MS: f32 = 1.5;
/// Fast enough that engine and road vibration must be visible.
const CLEARLY_MOVING_MS: f32 = 4.0;
/// A phone lying on a table stays around 0.02 to 0.05.
const MIN_VIBRATION: f32 = 0.12;
const GAP_MS: i64 = 10_000;

pub fn evaluate(samples: &[Sample], ctx: Context) -> Report {
    let mut reasons = Vec::new();

    let s: Vec<&Sample> = samples
        .iter()
        .filter(|p| valid_latlng(p.lat, p.lng) && p.spd.is_finite() && p.acc.is_finite())
        .collect();

    if samples.iter().any(|p| p.mock) {
        reasons.push(Reason::MockProvider);
    }
    if !ctx.chain_intact {
        reasons.push(Reason::BrokenChain);
    }
    if ctx.replay_ratio > 0.10 {
        reasons.push(Reason::Replay);
    }
    if time_warp(&s, &ctx) {
        reasons.push(Reason::TimeWarp);
    }

    let m = measure(&s);
    // A receiver glitch jumps out and back once in a while. Jumps never add
    // distance, so nothing is gained by them either.
    if m.teleports > 2 + m.pairs / 1800 || m.longest_jump > 10_000.0 {
        reasons.push(Reason::Teleport);
    }
    if m.distance > MIN_DISTANCE_M && m.gap_distance > m.distance * 0.3 {
        reasons.push(Reason::TooManyGaps);
    }
    if m.bad_accel as f64 > (m.pairs as f64 * 0.02).max(3.0) {
        reasons.push(Reason::ImpossibleAcceleration);
    }
    // Compared over the whole ride, so single noisy fixes cancel out.
    if m.doppler_distance > 500.0 {
        let ratio = m.sampled_distance / m.doppler_distance;
        if !(0.7..=1.4).contains(&ratio) {
            reasons.push(Reason::SpeedMismatch);
        }
    }

    let moving: Vec<&Sample> = s
        .iter()
        .copied()
        .filter(|p| p.spd > CLEARLY_MOVING_MS)
        .collect();
    if moving.len() >= 30 {
        check_vibration(&moving, &mut reasons);
        check_signal(&moving, &mut reasons);
        check_too_perfect(&moving, &mut reasons);
    }
    if !rotation_matches(&s) {
        reasons.push(Reason::NoRotation);
    }

    let duration_ms = match (s.first(), s.last()) {
        (Some(a), Some(b)) => (b.e - a.e).max(0),
        _ => 0,
    };
    let avg = if m.moving_ms > 0 {
        (m.distance / (m.moving_ms as f64 / 1000.0) * 3.6) as f32
    } else {
        0.0
    };
    if m.max_speed * 3.6 > 320.0 || (avg > 170.0 && m.moving_ms > 120_000) {
        reasons.push(Reason::NotAMotorcycle);
    }
    if m.distance < MIN_DISTANCE_M {
        reasons.push(Reason::TooShort);
    }
    if !ctx.device_trusted {
        reasons.push(Reason::DeviceUntrusted);
    }

    Report {
        verdict: worst(&reasons),
        reasons,
        distance_m: m.distance,
        duration_ms,
        moving_ms: m.moving_ms,
        max_speed_kmh: m.max_speed * 3.6,
        avg_speed_kmh: avg,
    }
}

fn worst(reasons: &[Reason]) -> Verdict {
    let rank = |v: Verdict| match v {
        Verdict::Verified => 0,
        Verdict::Unranked => 1,
        Verdict::Suspicious => 2,
        Verdict::Rejected => 3,
    };
    reasons
        .iter()
        .map(|r| r.severity())
        .max_by_key(|v| rank(*v))
        .unwrap_or(Verdict::Verified)
}

/// GNSS time, the phone's monotonic clock and the server clock must agree.
fn time_warp(s: &[&Sample], ctx: &Context) -> bool {
    let (Some(a), Some(b)) = (s.first(), s.last()) else {
        return false;
    };
    if s.windows(2).any(|w| w[1].e <= w[0].e || w[1].t < w[0].t) {
        return true;
    }
    let (gnss, mono) = (b.t - a.t, b.e - a.e);
    let slack = 5_000 + mono / 100;
    // A recording from another day carries another day's satellite time.
    let outside = a.t < ctx.server_start_ms - 120_000
        || b.t > ctx.server_start_ms + ctx.server_elapsed_ms + 120_000;
    outside || (gnss - mono).abs() > slack || mono > ctx.server_elapsed_ms + slack
}

#[derive(Default)]
struct Measured {
    distance: f64,
    gap_distance: f64,
    /// Same stretch measured by position and by Doppler speed.
    sampled_distance: f64,
    doppler_distance: f64,
    moving_ms: i64,
    max_speed: f32,
    teleports: usize,
    longest_jump: f64,
    bad_accel: usize,
    pairs: usize,
}

/// Faster than about 400 km/h, beyond what both accuracies explain. Metres and
/// seconds.
pub fn is_jump(d: f64, dt: f64, slack: f64) -> bool {
    d - slack > 110.0 * dt + 30.0
}

fn measure(s: &[&Sample]) -> Measured {
    let mut m = Measured::default();
    let good: Vec<&Sample> = s
        .iter()
        .copied()
        .filter(|p| p.acc <= MAX_ACCURACY_M)
        .collect();
    for w in good.windows(2) {
        let (a, b) = (w[0], w[1]);
        let dt = (b.e - a.e) as f64 / 1000.0;
        if dt <= 0.0 {
            continue;
        }
        m.pairs += 1;
        let d = distance_m((a.lat, a.lng), (b.lat, b.lng));
        let slack = (a.acc + b.acc) as f64;

        if is_jump(d, dt, slack) {
            m.teleports += 1;
            m.longest_jump = m.longest_jump.max(d);
            continue;
        }
        if dt * 1000.0 > GAP_MS as f64 {
            // Tunnels and dead spots: accept the straight line, but keep count.
            if d > slack {
                m.distance += d;
                m.gap_distance += d;
                m.moving_ms += (dt * 1000.0) as i64;
            }
            continue;
        }
        if ((b.spd - a.spd).abs() as f64) > 14.0 * dt.max(0.5) {
            m.bad_accel += 1;
        }
        if a.spd > MOVING_MS || b.spd > MOVING_MS {
            m.distance += d;
            m.sampled_distance += d;
            m.doppler_distance += (a.spd + b.spd) as f64 / 2.0 * dt;
            m.moving_ms += (dt * 1000.0) as i64;
        }
        // One spike is noise, two fixes in a row is a speed.
        m.max_speed = m.max_speed.max(a.spd.min(b.spd));
    }
    m
}

fn share(n: usize, total: usize) -> f32 {
    n as f32 / total.max(1) as f32
}

fn check_vibration(moving: &[&Sample], out: &mut Vec<Reason>) {
    let with: Vec<f32> = moving.iter().filter_map(|p| p.vib).collect();
    // Every phone has an accelerometer, so missing data is itself a failure.
    let alive = with.iter().filter(|v| **v >= MIN_VIBRATION).count();
    if share(alive, moving.len()) < 0.5 {
        out.push(Reason::NoVibration);
    }
}

fn check_signal(moving: &[&Sample], out: &mut Vec<Reason>) {
    let blind = moving.iter().filter(|p| p.sats < 4 || p.cn0 < 8.0).count();
    if share(blind, moving.len()) > 0.5 {
        out.push(Reason::NoSatellites);
        return;
    }
    // Real satellites sit at different elevations, so strengths spread out.
    // One transmitter imitating all of them gives nearly equal values.
    let flat = moving
        .iter()
        .filter(|p| p.sats >= 4 && p.cn0_sd < 0.8)
        .count();
    if share(flat, moving.len()) > 0.6 {
        out.push(Reason::FlatSignal);
    }
}

fn check_too_perfect(moving: &[&Sample], out: &mut Vec<Reason>) {
    let n = moving.len() - 1;
    let same = |f: &dyn Fn(&Sample) -> Option<f32>| {
        share(moving.windows(2).filter(|w| f(w[0]) == f(w[1])).count(), n)
    };
    if n >= 60 && same(&|p| p.alt) > 0.97 && same(&|p| Some(p.spd)) > 0.9 {
        out.push(Reason::TooPerfect);
    }
}

/// Every clear turn in the track should show up on the gyroscope.
fn rotation_matches(s: &[&Sample]) -> bool {
    let (mut turns, mut matched) = (0, 0);
    let mut i = 0;
    while i + 6 < s.len() {
        let w = &s[i..i + 7];
        let usable = w
            .iter()
            .all(|p| p.spd > 3.0 && p.brg.is_some() && p.yaw.is_some())
            && w[6].e - w[0].e < GAP_MS;
        if !usable {
            i += 1;
            continue;
        }
        let gps: f64 = w
            .windows(2)
            .map(|p| turn_deg(p[0].brg.unwrap() as f64, p[1].brg.unwrap() as f64))
            .sum();
        if gps.abs() < 40.0 {
            i += 1;
            continue;
        }
        let gyro: f64 = w[1..].iter().map(|p| p.yaw.unwrap() as f64).sum();
        turns += 1;
        if gyro.signum() == gps.signum() && gyro.abs() > gps.abs() * 0.35 {
            matched += 1;
        }
        i += 6;
    }
    turns < 4 || matched * 2 >= turns
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic noise in -1..1.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % 20_001) as f32 / 10_000.0 - 1.0
        }
    }

    /// A ten minute ride with stops, turns, vibration and receiver noise.
    fn real_ride() -> Vec<Sample> {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        let (mut lat, mut lng, mut spd, mut brg) = (-6.2000_f64, 106.8166_f64, 0.0_f32, 90.0_f32);
        (0..600)
            .map(|i| {
                let target = if i % 120 < 12 {
                    0.0
                } else {
                    12.0 + 5.0 * r.next()
                };
                spd += (target - spd).clamp(-3.0, 2.5);
                let turn = if i % 60 >= 40 && i % 60 < 46 && spd > 3.0 {
                    15.0
                } else {
                    r.next()
                };
                brg = (brg + turn).rem_euclid(360.0);
                let rad = (brg as f64).to_radians();
                lat += spd as f64 * rad.cos() / 111_195.0;
                lng += spd as f64 * rad.sin() / (111_195.0 * lat.to_radians().cos());
                Sample {
                    t: 1_790_000_000_000 + i * 1000,
                    e: 5_000_000 + i * 1000 + (r.next() * 20.0) as i64,
                    lat: lat + r.next() as f64 * 5e-6,
                    lng: lng + r.next() as f64 * 5e-6,
                    alt: Some(20.0 + r.next()),
                    spd: (spd + r.next() * 0.2).max(0.0),
                    brg: Some(brg),
                    acc: 4.0 + r.next(),
                    sats: 14,
                    cn0: 31.0 + r.next(),
                    cn0_sd: 5.0 + r.next(),
                    mock: false,
                    vib: Some(if spd > 1.0 { 1.4 + r.next() * 0.6 } else { 0.4 }),
                    yaw: Some(turn * 0.9 + r.next() * 2.0),
                }
            })
            .collect()
    }

    fn ctx() -> Context {
        Context {
            server_start_ms: 1_790_000_000_000 - 3_000,
            server_elapsed_ms: 605_000,
            device_trusted: true,
            chain_intact: true,
            replay_ratio: 0.0,
        }
    }

    fn reasons(s: &[Sample], c: Context) -> Vec<Reason> {
        evaluate(s, c).reasons
    }

    #[test]
    fn real_ride_is_verified() {
        let r = evaluate(&real_ride(), ctx());
        assert_eq!(r.verdict, Verdict::Verified, "{:?}", r.reasons);
        assert!(
            (4_500.0..8_500.0).contains(&r.distance_m),
            "{}",
            r.distance_m
        );
        assert!(r.max_speed_kmh < 75.0);
    }

    #[test]
    fn one_mocked_fix_rejects_the_ride() {
        let mut s = real_ride();
        s[300].mock = true;
        assert_eq!(evaluate(&s, ctx()).verdict, Verdict::Rejected);
    }

    #[test]
    fn phone_on_a_table_is_rejected() {
        let mut s = real_ride();
        for p in &mut s {
            p.vib = Some(0.03);
            p.yaw = Some(0.0);
        }
        let r = reasons(&s, ctx());
        assert!(
            r.contains(&Reason::NoVibration) && r.contains(&Reason::NoRotation),
            "{r:?}"
        );
    }

    #[test]
    fn missing_sensor_data_does_not_bypass_the_check() {
        let mut s = real_ride();
        s.iter_mut().for_each(|p| p.vib = None);
        assert!(reasons(&s, ctx()).contains(&Reason::NoVibration));
    }

    #[test]
    fn shaking_the_phone_does_not_fake_turns() {
        let mut s = real_ride();
        let mut r = Rng(42);
        s.iter_mut().for_each(|p| p.yaw = Some(r.next() * 8.0));
        assert!(reasons(&s, ctx()).contains(&Reason::NoRotation));
    }

    #[test]
    fn teleporting_is_rejected_but_a_glitch_is_not() {
        let honest = evaluate(&real_ride(), ctx());
        // One bad fix: out and straight back.
        let mut s = real_ride();
        s[300].lat += 0.05;
        let glitch = evaluate(&s, ctx());
        assert!(!glitch.reasons.contains(&Reason::Teleport));
        assert!(
            (glitch.distance_m - honest.distance_m).abs() < 100.0,
            "adds no distance"
        );
        for i in [100, 200, 400] {
            s[i..].iter_mut().for_each(|p| p.lat += 0.05);
        }
        assert!(reasons(&s, ctx()).contains(&Reason::Teleport));

        let mut far = real_ride();
        far[400..].iter_mut().for_each(|p| p.lng += 0.5);
        assert!(reasons(&far, ctx()).contains(&Reason::Teleport));
    }

    #[test]
    fn sped_up_recording_is_rejected() {
        // Ten minutes of data uploaded after one minute on the server clock.
        let c = Context {
            server_elapsed_ms: 60_000,
            ..ctx()
        };
        assert!(reasons(&real_ride(), c).contains(&Reason::TimeWarp));
        // Yesterday's recording.
        let c = Context {
            server_start_ms: 1_790_000_000_000 + 86_400_000,
            ..ctx()
        };
        assert!(reasons(&real_ride(), c).contains(&Reason::TimeWarp));
        // GNSS time running twice as fast as the phone clock.
        let mut s = real_ride();
        let t0 = s[0].t;
        s.iter_mut().for_each(|p| p.t = t0 + (p.t - t0) * 2);
        assert!(reasons(&s, ctx()).contains(&Reason::TimeWarp));
    }

    #[test]
    fn claimed_speed_must_match_positions() {
        let mut s = real_ride();
        s.iter_mut().for_each(|p| p.spd *= 2.0);
        assert!(reasons(&s, ctx()).contains(&Reason::SpeedMismatch));
    }

    #[test]
    fn single_transmitter_signal_is_suspicious() {
        let mut s = real_ride();
        s.iter_mut().for_each(|p| p.cn0_sd = 0.2);
        let r = evaluate(&s, ctx());
        assert_eq!(
            (r.verdict, r.reasons),
            (Verdict::Suspicious, vec![Reason::FlatSignal])
        );
    }

    #[test]
    fn replayed_and_tampered_rides_are_rejected() {
        let c = Context {
            replay_ratio: 0.9,
            ..ctx()
        };
        assert_eq!(reasons(&real_ride(), c), vec![Reason::Replay]);
        let c = Context {
            chain_intact: false,
            ..ctx()
        };
        assert_eq!(reasons(&real_ride(), c), vec![Reason::BrokenChain]);
    }

    #[test]
    fn unknown_device_is_unranked_not_accused() {
        let c = Context {
            device_trusted: false,
            ..ctx()
        };
        assert_eq!(evaluate(&real_ride(), c).verdict, Verdict::Unranked);
    }

    #[test]
    fn tunnel_gap_is_fine() {
        let mut s = real_ride();
        s.drain(200..245);
        let r = evaluate(&s, ctx());
        assert_eq!(r.verdict, Verdict::Verified, "{:?}", r.reasons);
    }

    #[test]
    fn empty_ride_does_not_panic() {
        assert_eq!(reasons(&[], ctx()), vec![Reason::TooShort]);
    }
}
