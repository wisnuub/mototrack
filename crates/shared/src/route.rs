//! Planned routes and the turn-by-turn guide. The browser and the Android
//! service run the same guide, so both say the same thing at the same spot.

use crate::{api::Place, geo::distance_m};
use serde::{Deserialize, Serialize};

pub const MAX_STOPS: usize = 12;
/// A rider who missed a turn by less than this is told to turn back; further
/// away, a new route is cheaper than going back.
pub const TURN_BACK_M: f64 = 150.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    Start,
    Straight,
    SlightRight,
    Right,
    SharpRight,
    UTurn,
    SharpLeft,
    Left,
    SlightLeft,
    KeepRight,
    KeepLeft,
    /// Which exit to take.
    Roundabout(u8),
    Merge,
    Ferry,
    /// Reached one of the stops, or the destination.
    Stop(usize),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// Index into the line where the turn happens.
    pub at: usize,
    pub turn: Turn,
    #[serde(default)]
    pub street: Option<String>,
    /// Riding time until the next step.
    pub secs: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Leg {
    pub km: f64,
    pub secs: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    /// Encoded polyline, six decimals.
    pub line: String,
    pub km: f64,
    pub secs: f64,
    /// One per stop after the start.
    pub legs: Vec<Leg>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteQuery {
    /// Latitude, longitude; the first one is the start.
    pub points: Vec<(f64, f64)>,
    /// For riding now: go around roads reported closed, jammed or flooded.
    #[serde(default)]
    pub live: bool,
}

/// A route with a name, kept in an account or shared with a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default)]
    pub id: uuid::Uuid,
    pub name: String,
    pub stops: Vec<Place>,
    /// Simplified line, only for drawing.
    pub line: String,
    pub km: f64,
    pub secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPlan {
    pub name: String,
    pub stops: Vec<Place>,
}

/// What the guide needs: the route and the stops after the start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trip {
    pub route: Route,
    pub stops: Vec<Place>,
}

// ---- Polyline ----

pub fn encode(line: &[(f64, f64)]) -> String {
    let mut out = String::new();
    let mut last = (0i64, 0i64);
    let mut put = |v: i64| {
        let mut v = if v < 0 { !(v << 1) } else { v << 1 };
        while v >= 0x20 {
            out.push((((v & 0x1f) | 0x20) as u8 + 63) as char);
            v >>= 5;
        }
        out.push((v as u8 + 63) as char);
    };
    for p in line {
        let q = ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64);
        put(q.0 - last.0);
        put(q.1 - last.1);
        last = q;
    }
    out
}

pub fn decode(s: &str) -> Vec<(f64, f64)> {
    let mut v = vec![];
    let mut at = (0i64, 0i64);
    let mut b = s.bytes();
    let mut next = || {
        let (mut shift, mut r) = (0u32, 0i64);
        loop {
            let c = b.next()?.checked_sub(63)? as i64;
            r |= (c & 0x1f) << shift;
            shift += 5;
            if c < 0x20 {
                return Some(if r & 1 == 1 { !(r >> 1) } else { r >> 1 });
            }
            if shift > 40 {
                return None;
            }
        }
    };
    while let Some(dla) = next() {
        let Some(dlo) = next() else { break };
        at = (at.0 + dla, at.1 + dlo);
        v.push((at.0 as f64 / 1e6, at.1 as f64 / 1e6));
    }
    v
}

/// Position on the segment a-b closest to p: distance in metres and 0..=1.
fn project(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    const M: f64 = 111_195.0;
    let k = p.0.to_radians().cos();
    let (bx, by) = ((b.1 - a.1) * k * M, (b.0 - a.0) * M);
    let (px, py) = ((p.1 - a.1) * k * M, (p.0 - a.0) * M);
    let len = bx * bx + by * by;
    let t = if len > 0.0 {
        ((px * bx + py * by) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((px - bx * t).hypot(py - by * t), t)
}

/// Metres from p to the closest point of a line.
pub fn distance_to_line(p: (f64, f64), line: &[(f64, f64)]) -> f64 {
    match line {
        [] => f64::INFINITY,
        [one] => crate::geo::distance_m(p, *one),
        _ => line
            .windows(2)
            .map(|w| project(p, w[0], w[1]).0)
            .fold(f64::INFINITY, f64::min),
    }
}

/// Douglas-Peucker: drops points that stay within `tolerance` metres.
pub fn simplify(line: &[(f64, f64)], tolerance: f64) -> Vec<(f64, f64)> {
    if line.len() < 3 {
        return line.to_vec();
    }
    let mut keep = vec![false; line.len()];
    (keep[0], keep[line.len() - 1]) = (true, true);
    let mut todo = vec![(0, line.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let far = (a + 1..b)
            .map(|i| (project(line[i], line[a], line[b]).0, i))
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((d, i)) = far
            && d > tolerance
        {
            keep[i] = true;
            todo.extend([(a, i), (i, b)]);
        }
    }
    line.iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

// ---- Wording ----

impl Step {
    /// "Belok kiri ke Jalan Pajajaran"
    pub fn text(&self, stops: &[Place]) -> String {
        let what = match self.turn {
            Turn::Start => "Jalan",
            Turn::Straight | Turn::Merge => "Lurus terus",
            Turn::SlightRight => "Serong kanan",
            Turn::Right => "Belok kanan",
            Turn::SharpRight => "Belok tajam ke kanan",
            Turn::UTurn => "Putar balik",
            Turn::SharpLeft => "Belok tajam ke kiri",
            Turn::Left => "Belok kiri",
            Turn::SlightLeft => "Serong kiri",
            Turn::KeepRight => "Ambil jalur kanan",
            Turn::KeepLeft => "Ambil jalur kiri",
            Turn::Roundabout(n) => {
                return match &self.street {
                    Some(s) => format!("Di bundaran, keluar ke {s}"),
                    None => format!("Di bundaran, ambil jalan keluar ke-{}", n.max(1)),
                };
            }
            Turn::Ferry => "Naik kapal feri",
            Turn::Stop(i) => {
                let name = stops.get(i).map_or("tujuan", |p| p.name.as_str());
                return if i + 1 >= stops.len() {
                    format!("Sampai di {name}")
                } else {
                    format!("Mampir di {name}")
                };
            }
        };
        match &self.street {
            Some(s) if matches!(self.turn, Turn::Start | Turn::Straight | Turn::Merge) => {
                format!("{what} di {s}")
            }
            Some(s) => format!("{what} ke {s}"),
            None => what.into(),
        }
    }
}

/// Rounded the way a person would say it.
pub fn say_distance(m: f64) -> String {
    if m >= 950.0 {
        let km = (m / 100.0).round() / 10.0;
        if km.fract() == 0.0 || km >= 10.0 {
            format!("{km:.0} kilometer")
        } else {
            format!("{km:.1} kilometer").replace('.', ",")
        }
    } else {
        format!("{} meter", ((m / 50.0).round() * 50.0).max(50.0))
    }
}

// ---- Guide ----

/// What the rider sees right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    /// Index of the next step.
    pub step: usize,
    pub to_step_m: f64,
    pub left_m: f64,
    pub left_secs: f64,
    /// Left the route; a new one is needed.
    pub off: bool,
    /// Just missed a turn: turn around instead of a new route.
    #[serde(default)]
    pub back: bool,
    pub arrived: bool,
    /// Stops already behind the rider.
    pub passed: usize,
    /// Read this out loud now.
    #[serde(skip)]
    pub say: Option<String>,
}

pub struct Navigator {
    trip: Trip,
    line: Vec<(f64, f64)>,
    /// Metres from the start to each point of the line.
    along: Vec<f64>,
    /// Metres from the start to the rider.
    at: f64,
    /// Announcement already made: step and how close it was.
    said: (usize, u8),
    lost: u8,
    /// Has been on the route at least once; only then can a turn be missed.
    joined: bool,
    guide: Guide,
}

impl Navigator {
    /// None when the route has no line.
    pub fn new(trip: Trip) -> Option<Self> {
        let line = decode(&trip.route.line);
        if line.len() < 2
            || trip.route.steps.is_empty()
            || trip.route.steps.iter().any(|s| s.at >= line.len())
        {
            return None;
        }
        let mut along = Vec::with_capacity(line.len());
        let mut sum = 0.0;
        along.push(0.0);
        for w in line.windows(2) {
            sum += distance_m(w[0], w[1]);
            along.push(sum);
        }
        let mut me = Self {
            trip,
            line,
            along,
            at: 0.0,
            said: (0, 0),
            lost: 0,
            joined: false,
            guide: Guide::default(),
        };
        me.measure();
        let first = &me.trip.route.steps[0];
        let mut say = first.text(&me.trip.stops);
        if let Some(next) = me.trip.route.steps.get(1) {
            let ahead = format!(
                "{} lagi, {}",
                say_distance(me.guide.to_step_m),
                lower(&next.text(&me.trip.stops))
            );
            // "Jalan" alone says nothing.
            say = match me.trip.route.steps[0].street {
                Some(_) => format!("{say}. {ahead}"),
                None => ahead,
            };
            // Already covered by the opening sentence.
            me.said = (1, 1);
        }
        me.guide.say = Some(say);
        Some(me)
    }

    pub fn trip(&self) -> &Trip {
        &self.trip
    }
    pub fn guide(&self) -> &Guide {
        &self.guide
    }
    pub fn next_text(&self) -> String {
        self.trip.route.steps[self.guide.step].text(&self.trip.stops)
    }

    /// Closest spot on the part of the line between two distances.
    fn nearest(&self, p: (f64, f64), from: f64, to: f64) -> (f64, f64) {
        let a = self
            .along
            .partition_point(|m| *m <= from)
            .saturating_sub(1)
            .min(self.line.len() - 2);
        let mut best = (f64::INFINITY, f64::INFINITY, self.at);
        for i in a..self.line.len() - 1 {
            if self.along[i] > to {
                break;
            }
            let (d, t) = project(p, self.line[i], self.line[i + 1]);
            let m = self.along[i] + (self.along[i + 1] - self.along[i]) * t;
            // Where the way back uses the same road, riders move forward.
            let ahead = m - self.at;
            let score = d + if ahead < 0.0 {
                -ahead * 0.2
            } else {
                ahead * 0.02
            };
            if score < best.0 {
                best = (score, d, m);
            }
        }
        (best.1, best.2)
    }

    /// The point on the line `m` metres from the start.
    fn point(&self, m: f64) -> (f64, f64) {
        let i = self
            .along
            .partition_point(|x| *x <= m)
            .saturating_sub(1)
            .min(self.line.len() - 2);
        let span = (self.along[i + 1] - self.along[i]).max(1e-9);
        let t = ((m - self.along[i]) / span).clamp(0.0, 1.0);
        let (a, b) = (self.line[i], self.line[i + 1]);
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    }

    /// Whether one of these spots lies on the route ahead, within the next
    /// `ahead_m` metres. Spots already behind the rider do not count.
    pub fn blocked(&self, spots: &[(f64, f64)], ahead_m: f64) -> bool {
        let (from, to) = (self.at, self.at + ahead_m);
        spots.iter().any(|p| {
            (0..self.line.len() - 1).any(|i| {
                self.along[i + 1] >= from
                    && self.along[i] <= to
                    && project(*p, self.line[i], self.line[i + 1]).0 < 30.0
            })
        })
    }

    /// Distances and the next step for the current position.
    fn measure(&mut self) {
        let steps = &self.trip.route.steps;
        let total = *self.along.last().expect("checked");
        // A turn is behind the rider a few metres after the corner.
        let next = steps
            .iter()
            .position(|s| self.along[s.at] + 8.0 > self.at && s.turn != Turn::Start)
            .unwrap_or(steps.len() - 1);
        let to = (self.along[steps[next].at] - self.at).max(0.0);
        let before = next.saturating_sub(1);
        let span = (self.along[steps[next].at] - self.along[steps[before].at]).max(1.0);
        let here = steps[before].secs * (to / span).min(1.0);
        self.guide.step = next;
        self.guide.to_step_m = to;
        self.guide.left_m = (total - self.at).max(0.0);
        self.guide.left_secs = here + steps[next..].iter().map(|s| s.secs).sum::<f64>();
        self.guide.passed = steps[..next]
            .iter()
            .filter(|s| matches!(s.turn, Turn::Stop(_)))
            .count();
    }

    pub fn update(&mut self, p: (f64, f64), accuracy_m: f64, speed_ms: f64) -> &Guide {
        self.guide.say = None;
        if self.guide.arrived || accuracy_m > 60.0 {
            return &self.guide;
        }
        // Look ahead first: routes cross themselves and go out and back.
        let limit = 35.0 + accuracy_m;
        let mut hit = self.nearest(p, self.at - 60.0, self.at + 400.0 + speed_ms * 10.0);
        if hit.0 > limit {
            hit = self.nearest(p, 0.0, f64::INFINITY);
        }
        if hit.0 > limit {
            self.lost = self.lost.saturating_add(1);
            if self.lost >= 5 {
                // Close to where the route was left: going back is quicker.
                let back = self.joined && distance_m(p, self.point(self.at)) <= TURN_BACK_M;
                if back && !self.guide.back {
                    self.guide.say = Some("Putar balik, kamu melewatkan belokan".into());
                }
                self.guide.back = back;
                self.guide.off = !back;
            }
            return &self.guide;
        }
        self.lost = 0;
        self.joined = true;
        self.guide.off = false;
        self.guide.back = false;
        self.at = hit.1;
        self.measure();

        let last = self.trip.route.steps.len() - 1;
        if self.guide.step == last && self.guide.to_step_m < 30.0 {
            self.guide.arrived = true;
            self.guide.say = Some(self.next_text());
            return &self.guide;
        }
        // Roughly 30 seconds ahead, then again right before the turn.
        let far = (speed_ms * 30.0).clamp(200.0, 800.0);
        let near = (speed_ms * 8.0).clamp(45.0, 140.0);
        let m = self.guide.to_step_m;
        let stage = if m <= near {
            2
        } else if m <= far {
            1
        } else {
            0
        };
        if self.guide.step != self.said.0 {
            self.said = (self.guide.step, 0);
        }
        if stage > self.said.1 {
            self.said.1 = stage;
            let text = self.next_text();
            self.guide.say = match stage {
                2 => Some(text),
                // The short call follows within seconds anyway.
                _ if m < near + 25.0 => None,
                _ => Some(format!("{} lagi, {}", say_distance(m), lower(&text))),
            };
        }
        &self.guide
    }
}

fn lower(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_lowercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> Place {
        Place {
            name: name.into(),
            lat: 0.0,
            lng: 0.0,
        }
    }

    /// 1 km north, right turn, 1 km east, stop, 1 km back west.
    fn trip() -> Trip {
        let k = 1000.0 / 111_195.0;
        let mut line = vec![];
        line.extend((0..=20).map(|i| (k * i as f64 / 20.0, 0.0)));
        line.extend((1..=20).map(|i| (k, k * i as f64 / 20.0)));
        line.extend((1..=20).map(|i| (k, k - k * i as f64 / 20.0)));
        let step = |at, turn, street: Option<&str>| Step {
            at,
            turn,
            street: street.map(Into::into),
            secs: if at == 60 { 0.0 } else { 100.0 },
        };
        Trip {
            route: Route {
                line: encode(&line),
                km: 3.0,
                secs: 300.0,
                legs: vec![],
                steps: vec![
                    step(0, Turn::Start, Some("Jalan Utara")),
                    step(20, Turn::Right, Some("Jalan Timur")),
                    step(40, Turn::Stop(0), None),
                    step(60, Turn::Stop(1), None),
                ],
            },
            stops: vec![place("Warung"), place("Rumah")],
        }
    }

    fn at(m: f64) -> (f64, f64) {
        let k = 1.0 / 111_195.0;
        match m {
            m if m <= 1000.0 => (m * k, 0.0),
            m if m <= 2000.0 => (1000.0 * k, (m - 1000.0) * k),
            m => (1000.0 * k, (3000.0 - m) * k),
        }
    }

    #[test]
    fn polyline_round_trip() {
        let l = vec![
            (-6.2, 106.816666),
            (-6.200001, 106.9),
            (7.25, -0.5),
            (7.25, -0.5),
        ];
        assert_eq!(decode(&encode(&l)), l);
        assert_eq!(decode("").len(), 0);
        decode("~~~~~~~~~~~~~~~~~~~~~~");
        decode("kota Bogör");
    }

    #[test]
    fn simplify_keeps_corners() {
        let l = decode(&trip().route.line);
        assert_eq!(simplify(&l, 10.0).len(), 4);
    }

    #[test]
    fn a_whole_ride() {
        let mut n = Navigator::new(trip()).unwrap();
        assert_eq!(
            n.guide().say.as_deref(),
            Some("Jalan di Jalan Utara. 1 kilometer lagi, belok kanan ke Jalan Timur")
        );
        let mut said = vec![];
        for i in 1..=300 {
            let g = n.update(at(i as f64 * 10.0), 5.0, 10.0);
            assert!(!g.off);
            let left = 3000.0 - i as f64 * 10.0;
            assert!((g.left_m - left).abs() < 12.0, "{i}: {g:?}");
            assert!((g.left_secs - left / 10.0).abs() < 3.0, "{i}: {g:?}");
            assert_eq!(g.passed, (i > 200) as usize, "{i}");
            said.extend(g.say.clone());
            if g.arrived {
                break;
            }
        }
        assert_eq!(
            said,
            [
                "Belok kanan ke Jalan Timur",
                "300 meter lagi, mampir di Warung",
                "Mampir di Warung",
                "300 meter lagi, sampai di Rumah",
                "Sampai di Rumah",
                "Sampai di Rumah"
            ]
            .map(String::from)[..said.len()]
        );
        assert!(n.guide().arrived);
    }

    #[test]
    fn leaving_the_route_is_noticed() {
        let mut n = Navigator::new(trip()).unwrap();
        n.update(at(500.0), 5.0, 10.0);
        let away = (at(500.0).0, 0.002);
        for i in 0..5 {
            assert_eq!(n.update(away, 5.0, 10.0).off, i == 4);
        }
        assert!(!n.update(at(510.0), 5.0, 10.0).off);
        // A vague fix proves nothing.
        for _ in 0..9 {
            assert!(!n.update(away, 500.0, 10.0).off);
        }
    }

    #[test]
    fn a_missed_turn_close_by_means_turn_back() {
        let mut n = Navigator::new(trip()).unwrap();
        for m in (100..=1000).step_by(100) {
            n.update(at(m as f64), 5.0, 10.0);
        }
        // Rode on straight past the right turn at 1 km.
        let k = 1.0 / 111_195.0;
        let past = |m: f64| ((1000.0 + m) * k, 0.0);
        let mut said = vec![];
        for m in [40.0, 55.0, 70.0, 85.0, 100.0, 115.0] {
            let g = n.update(past(m), 5.0, 10.0);
            said.extend(g.say.clone());
        }
        assert!(n.guide().back && !n.guide().off);
        assert_eq!(said, ["Putar balik, kamu melewatkan belokan"]);
        // Too far now: a new route instead.
        let g = n.update(past(200.0), 5.0, 10.0);
        assert!(g.off && !g.back);
        // Back on the route clears both.
        let g = n.update(at(1010.0), 5.0, 10.0);
        assert!(!g.off && !g.back);
    }

    #[test]
    fn far_from_the_route_at_the_start_is_not_a_missed_turn() {
        let mut n = Navigator::new(trip()).unwrap();
        let away = (0.0, 0.001);
        for _ in 0..5 {
            n.update(away, 5.0, 10.0);
        }
        assert!(n.guide().off && !n.guide().back);
    }

    #[test]
    fn a_closed_road_ahead_blocks_the_route() {
        let mut n = Navigator::new(trip()).unwrap();
        n.update(at(500.0), 5.0, 10.0);
        assert!(n.blocked(&[at(1500.0)], 5000.0));
        assert!(!n.blocked(&[at(1500.0)], 500.0));
        // Behind the rider, or beside the road.
        assert!(!n.blocked(&[at(200.0)], 5000.0));
        assert!(!n.blocked(&[(at(800.0).0, 0.001)], 5000.0));
    }

    #[test]
    fn joining_halfway() {
        let mut n = Navigator::new(trip()).unwrap();
        let g = n.update(at(1500.0), 5.0, 10.0);
        assert!((g.left_m - 1500.0).abs() < 5.0);
    }

    #[test]
    fn distances_are_spoken_naturally() {
        assert_eq!(say_distance(30.0), "50 meter");
        assert_eq!(say_distance(312.0), "300 meter");
        assert_eq!(say_distance(1540.0), "1,5 kilometer");
        assert_eq!(say_distance(14_200.0), "14 kilometer");
    }
}
