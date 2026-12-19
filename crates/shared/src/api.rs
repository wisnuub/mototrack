//! REST request and response bodies.

use crate::trust::{Reason, Verdict};
use crate::ws::RiderPos;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignUp {
    pub name: String,
    pub username: String,
    pub email: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignIn {
    /// Email or username.
    pub login: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Me {
    pub id: Uuid,
    pub name: String,
    pub username: Option<String>,
    pub email: String,
    /// Hide from the public Hall of Fame.
    pub hof_hidden: bool,
    /// Profile photo, see `avatar_url` in the web app.
    #[serde(default)]
    pub avatar: Option<Uuid>,
    #[serde(default)]
    pub badge: Option<Badge>,
    /// Titles won last month.
    #[serde(default)]
    pub titles: Vec<HofBoard>,
}

/// A mark given by hand to an account that was checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Badge {
    /// A brand, club or dealer.
    Official,
    /// Makes the app.
    Dev,
}

impl Badge {
    pub fn parse(s: Option<&str>) -> Option<Badge> {
        match s? {
            "official" => Some(Badge::Official),
            "dev" => Some(Badge::Dev),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Badge::Official => "official",
            Badge::Dev => "dev",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub token: String,
    pub user: Me,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MePatch {
    pub name: Option<String>,
    pub username: Option<String>,
    pub hof_hidden: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasswordChange {
    pub old: String,
    pub new: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteAccount {
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lng: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub id: Uuid,
    pub name: String,
    pub username: Option<String>,
    pub owner: bool,
    /// Brand id and model of the rider's main bike.
    pub bike_brand: Option<String>,
    pub bike_model: Option<String>,
    pub plate: Option<String>,
    /// Cover photo of that bike.
    #[serde(default)]
    pub bike_photo: Option<Uuid>,
    #[serde(default)]
    pub avatar: Option<Uuid>,
    /// Last shared position, absent when the rider is hidden.
    pub last: Option<RiderPos>,
    pub sos: bool,
    #[serde(default)]
    pub badge: Option<Badge>,
    /// Titles won last month.
    #[serde(default)]
    pub titles: Vec<HofBoard>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    pub code: String,
    pub owner: Uuid,
    pub destination: Option<Place>,
    /// The shared route; its last stop is the destination.
    #[serde(default)]
    pub plan: Option<crate::route::Plan>,
    /// Where and when the group meets for its next ride.
    #[serde(default)]
    pub meetup: Option<Meetup>,
    /// Whether I show my position to this group.
    pub sharing: bool,
    pub unread: i64,
    pub members: Vec<Member>,
}

/// Answer to "are you coming?".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Yes,
    No,
    Maybe,
}

impl Answer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::No => "no",
            Self::Maybe => "maybe",
        }
    }
    pub fn parse(s: Option<&str>) -> Option<Self> {
        match s? {
            "yes" => Some(Self::Yes),
            "no" => Some(Self::No),
            "maybe" => Some(Self::Maybe),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeetupSpec {
    pub place: Place,
    /// Unix ms.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meetup {
    pub id: Uuid,
    #[serde(flatten)]
    pub spec: MeetupSpec,
    pub by: Option<Uuid>,
    /// Members who answered or arrived; the others have not said.
    pub answers: Vec<MeetupAnswer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeetupAnswer {
    pub user: Uuid,
    pub answer: Option<Answer>,
    /// Unix ms, noticed from the live position.
    #[serde(default)]
    pub arrived: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnswerBody {
    pub answer: Answer,
}

/// What happened to a rider today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RideLogKind {
    /// Reached the meeting point.
    Arrived,
    /// The phone went quiet in the middle of a ride.
    Lost,
    /// Heard from again.
    Back,
}

impl RideLogKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Arrived => "arrived",
            Self::Lost => "lost",
            Self::Back => "back",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "arrived" => Self::Arrived,
            "lost" => Self::Lost,
            _ => Self::Back,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RideLogEntry {
    pub id: i64,
    pub user: Uuid,
    pub name: String,
    pub kind: RideLogKind,
    /// Last battery level and position, for a lost rider.
    #[serde(default)]
    pub battery: Option<u8>,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lng: Option<f64>,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewGroup {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinGroup {
    pub code: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupPatch {
    pub name: Option<String>,
    pub sharing: Option<bool>,
    /// `Some(None)` clears the destination.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub destination: Option<Option<Place>>,
}

/// Distinguishes a missing field from an explicit null.
mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    pub fn serialize<S: Serializer, T: Serialize>(
        v: &Option<Option<T>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        v.as_ref().and_then(|x| x.as_ref()).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
        d: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(d).map(Some)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewMessage {
    pub kind: crate::ws::MessageKind,
    pub body: String,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lng: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SosBody {
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lng: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bike {
    pub id: Uuid,
    #[serde(flatten)]
    pub spec: BikeSpec,
    /// Distance from recorded rides, km.
    pub ridden_km: f64,
    /// Cover first.
    #[serde(default)]
    pub photos: Vec<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogKind {
    Service,
    Mod,
}

/// Something done to a bike: a service or a modification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: Uuid,
    #[serde(flatten)]
    pub spec: LogSpec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogSpec {
    pub kind: LogKind,
    /// "oil", "chain", "exhaust": see the lists in the web app.
    pub part: String,
    /// Product or workshop.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    /// Rupiah.
    #[serde(default)]
    pub cost: Option<i32>,
    #[serde(default)]
    pub km: Option<i32>,
    /// `YYYY-MM-DD`
    pub day: String,
    /// One of the bike's photos, showing the result.
    #[serde(default)]
    pub photo: Option<Uuid>,
}

/// Roads several riders use.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HeatCell {
    pub lat: f64,
    pub lng: f64,
    pub riders: i64,
    /// Riders who went 100 km/h or faster here.
    #[serde(default)]
    pub speeders: i64,
}

/// A place where riders speed, about 500 m across.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedSpot {
    pub lat: f64,
    pub lng: f64,
    /// Riders who went 100 km/h or faster here.
    pub speeders: i64,
    /// Rides that did.
    pub passes: i64,
    pub top_kmh: f32,
    /// Rides per hour of the day, WIB, 0 to 23.
    pub hours: Vec<i64>,
}

/// One rider's fastest pass through a spot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Speeder {
    pub id: Uuid,
    pub name: String,
    pub avatar: Option<Uuid>,
    pub bike_brand: Option<String>,
    pub bike: Option<String>,
    pub kmh: f32,
    /// Unix ms, when known.
    pub at: Option<i64>,
    pub passes: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpotDetail {
    pub spot: SpeedSpot,
    pub riders: Vec<Speeder>,
    /// Riders hidden from the Hall of Fame, counted but not named.
    pub hidden: i64,
}

// ---- Community ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// Touring, sunmori: riding somewhere together.
    Ride,
    /// Kopdar: meeting at one place.
    Meet,
    /// Road news: police check, flood, accident. Short lived.
    Info,
}

/// What a piece of road news is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfoTag {
    Razia,
    Macet,
    Tutup,
    Banjir,
    Kecelakaan,
    Rusak,
}

impl InfoTag {
    pub const ALL: [InfoTag; 6] = [
        Self::Razia,
        Self::Macet,
        Self::Tutup,
        Self::Banjir,
        Self::Kecelakaan,
        Self::Rusak,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Razia => "razia",
            Self::Macet => "macet",
            Self::Tutup => "tutup",
            Self::Banjir => "banjir",
            Self::Kecelakaan => "kecelakaan",
            Self::Rusak => "rusak",
        }
    }
    pub fn parse(s: Option<&str>) -> Option<Self> {
        Self::ALL.into_iter().find(|t| Some(t.as_str()) == s)
    }
    /// Live routes go around these.
    pub fn avoid(self) -> bool {
        matches!(self, Self::Macet | Self::Tutup | Self::Banjir)
    }
}

impl EventKind {
    /// Longest an event of this kind may last, hours. Official accounts run
    /// expos and launches over two weeks.
    pub fn max_hours(self, official: bool) -> i64 {
        match self {
            EventKind::Info => 12,
            _ if official => 14 * 24,
            _ => 72,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventSpec {
    pub kind: EventKind,
    pub title: String,
    #[serde(default)]
    pub note: Option<String>,
    pub place: Place,
    /// Unix ms.
    pub starts_at: i64,
    pub ends_at: i64,
    /// Only this group sees it. None: everyone nearby.
    #[serde(default)]
    pub group: Option<Uuid>,
    /// Rupiah per person: 0 is free, None not said.
    #[serde(default)]
    pub price: Option<i64>,
    /// Where to book: an https link or a WhatsApp number. Official accounts only.
    #[serde(default)]
    pub booking: Option<String>,
    /// Road news only: what it is about.
    #[serde(default)]
    pub tag: Option<InfoTag>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: Uuid,
    #[serde(flatten)]
    pub spec: EventSpec,
    pub group_name: Option<String>,
    pub by: Uuid,
    pub by_name: String,
    pub by_avatar: Option<Uuid>,
    /// Made by an account checked by hand.
    #[serde(default)]
    pub by_badge: Option<Badge>,
    #[serde(default)]
    pub poster: Option<Uuid>,
    /// Going to a ride or meetup; for road news, thanks.
    pub going: i64,
    pub me_going: bool,
    /// I may delete it: mine, or in a group I own.
    pub mine: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Going {
    pub going: bool,
}

/// What anyone may see of a rider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rider {
    pub id: Uuid,
    pub name: String,
    pub username: Option<String>,
    pub avatar: Option<Uuid>,
    /// Verified km, absent when hidden from the Hall of Fame.
    pub verified_km: Option<f64>,
    /// Thanks for the road news this rider shared.
    #[serde(default)]
    pub thanks: i64,
    #[serde(default)]
    pub badge: Option<Badge>,
    /// Titles won last month.
    #[serde(default)]
    pub titles: Vec<HofBoard>,
    pub bikes: Vec<RiderBike>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiderBike {
    pub brand: String,
    pub model: String,
    pub year: Option<i32>,
    pub nickname: Option<String>,
    pub photos: Vec<Uuid>,
    /// Modifications, newest first, without what they cost.
    pub mods: Vec<RiderMod>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiderMod {
    pub part: String,
    pub title: Option<String>,
    pub photo: Option<Uuid>,
    pub day: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BikeSpec {
    /// Catalog brand id, for example "royal-enfield".
    pub brand: String,
    pub model: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub cc: Option<i32>,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(default)]
    pub plate: Option<String>,
    #[serde(default)]
    pub odometer_km: i32,
    /// Odometer at the last oil change and the interval until the next one.
    #[serde(default)]
    pub oil_km: Option<i32>,
    #[serde(default)]
    pub oil_every_km: Option<i32>,
    #[serde(default)]
    pub main: bool,
}

// ---- Device attestation and rides ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Challenge {
    pub id: Uuid,
    /// Hex, 32 bytes.
    pub challenge: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Enroll {
    pub challenge_id: Uuid,
    pub model: String,
    /// Key attestation certificate chain, leaf first, base64 DER.
    pub chain: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub id: Uuid,
    pub model: String,
    pub trusted: bool,
    /// Why the device is not trusted, ready to show.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartRide {
    pub device: Option<Uuid>,
    pub bike: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RideStarted {
    pub id: Uuid,
    /// First link of the batch hash chain, hex.
    pub seed: String,
}

/// Uploaded as raw bytes so the signature covers exactly what was sent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RideBatch {
    pub ride: Uuid,
    pub seq: i32,
    /// SHA-256 of the previous batch body, or the seed for seq 0. Hex.
    pub prev: String,
    pub samples: Vec<crate::trust::Sample>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinishRide {
    /// Number of batches the device sent, so missing ones are noticed.
    pub batches: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ride {
    pub id: Uuid,
    pub started_at: i64,
    pub finished: bool,
    pub distance_km: f64,
    pub duration_ms: i64,
    pub moving_ms: i64,
    pub avg_speed_kmh: f32,
    #[serde(default)]
    pub max_speed_kmh: f32,
    pub bike: Option<String>,
    pub bike_brand: Option<String>,
    pub verdict: Verdict,
    pub reasons: Vec<Reason>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RideTrack {
    pub ride: Ride,
    /// [lng, lat] pairs, GeoJSON order.
    pub line: Vec<[f64; 2]>,
}

// ---- Hall of Fame ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HofBoard {
    Distance,
    Longest,
    Days,
    Groups,
    /// Thanks collected for road news.
    Helpers,
}

impl HofBoard {
    /// Boards whose winner of last month carries a title through this month.
    pub const TITLED: [HofBoard; 4] = [
        HofBoard::Distance,
        HofBoard::Longest,
        HofBoard::Days,
        HofBoard::Helpers,
    ];

    /// The title last month's number one carries.
    pub fn title(self) -> Option<&'static str> {
        match self {
            HofBoard::Distance => Some("Touring Master"),
            HofBoard::Longest => Some("Penjelajah"),
            HofBoard::Days => Some("Rider Rajin"),
            HofBoard::Helpers => Some("Pahlawan Jalan"),
            HofBoard::Groups => None,
        }
    }
}

/// Who carries a title this month.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Holder {
    pub board: HofBoard,
    pub id: Uuid,
    pub name: String,
    pub avatar: Option<Uuid>,
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HofPeriod {
    Month,
    Year,
    All,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HofRow {
    pub rank: i64,
    pub id: Uuid,
    pub name: String,
    pub detail: Option<String>,
    pub bike_brand: Option<String>,
    #[serde(default)]
    pub avatar: Option<Uuid>,
    pub value: f64,
    pub me: bool,
    #[serde(default)]
    pub titles: Vec<HofBoard>,
    #[serde(default)]
    pub badge: Option<Badge>,
}

/// Winner of a finished month.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Champion {
    /// First day of the month, `YYYY-MM-DD`.
    pub month: String,
    pub name: String,
    pub bike: Option<String>,
    pub bike_brand: Option<String>,
    pub distance_km: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hof {
    pub rows: Vec<HofRow>,
    pub champions: Vec<Champion>,
    /// This month's title holders, from last month's boards.
    #[serde(default)]
    pub holders: Vec<Holder>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_patch_tells_missing_from_null() {
        let p: GroupPatch = serde_json::from_str("{}").unwrap();
        assert!(p.destination.is_none());
        let p: GroupPatch = serde_json::from_str(r#"{"destination":null}"#).unwrap();
        assert_eq!(p.destination, Some(None));
        assert_eq!(
            serde_json::to_string(&p).unwrap(),
            r#"{"name":null,"sharing":null,"destination":null}"#
        );
    }
}
