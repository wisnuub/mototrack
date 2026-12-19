//! Realtime protocol. Text frames carry JSON, binary frames carry voice.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    /// Browser or the WebView inside the app.
    Ui,
    /// The Android foreground service, alive with the screen off.
    Device,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    Auth {
        token: String,
        kind: ClientKind,
        /// Enrolled device id plus its signature over the nonce from `Hello`.
        #[serde(default)]
        device: Option<Uuid>,
        #[serde(default)]
        sig: Option<String>,
    },
    Pos(LivePos),
    /// Stop sharing right now: the rider disappears from every group map.
    Hide,
    VoiceJoin {
        group: Uuid,
    },
    VoiceLeave,
    VoiceMute {
        muted: bool,
    },
    Ping,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LivePos {
    pub lat: f64,
    pub lng: f64,
    #[serde(default)]
    pub speed_kmh: f32,
    #[serde(default)]
    pub heading: Option<f32>,
    #[serde(default)]
    pub accuracy: f32,
    #[serde(default)]
    pub battery: Option<u8>,
    #[serde(default)]
    pub charging: bool,
    /// True while a ride is being recorded.
    #[serde(default)]
    pub riding: bool,
    /// Reported by the OS when a mock location provider produced this fix.
    #[serde(default)]
    pub mock: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiderPos {
    pub user: Uuid,
    #[serde(flatten)]
    pub pos: LivePos,
    /// Unix milliseconds, server clock.
    pub at: i64,
    /// Sent by a phone whose hardware key proved it runs our genuine app.
    #[serde(default)]
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoicePeer {
    pub user: Uuid,
    pub name: String,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: i64,
    pub group: Uuid,
    pub user: Uuid,
    pub name: String,
    pub kind: MessageKind,
    pub body: String,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lng: Option<f64>,
    pub at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    Text,
    /// One-tap status such as "Isi bensin".
    Quick,
    Location,
    Sos,
    System,
}

impl MessageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Quick => "quick",
            Self::Location => "location",
            Self::Sos => "sos",
            Self::System => "system",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "quick" => Self::Quick,
            "location" => Self::Location,
            "sos" => Self::Sos,
            "system" => Self::System,
            _ => Self::Text,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    /// First frame on every connection.
    Hello {
        nonce: String,
    },
    Ready {
        user: Uuid,
    },
    AuthFailed,
    Pos(RiderPos),
    Hidden {
        user: Uuid,
    },
    Chat(ChatMessage),
    /// Full participant list of a group's voice room.
    Voice {
        group: Uuid,
        peers: Vec<VoicePeer>,
    },
    /// Another device of the same account took over the intercom.
    VoiceKicked,
    Sos {
        group: Uuid,
        user: Uuid,
        name: String,
        lat: Option<f64>,
        lng: Option<f64>,
        at: i64,
    },
    SosEnd {
        group: Uuid,
        user: Uuid,
    },
    /// Membership, name or destination changed: refetch.
    GroupChanged {
        group: Uuid,
    },
    /// A riding member went quiet: shown greyed out until heard from again.
    Stale {
        user: Uuid,
    },
    /// Something for the group's ride log of today. A lost rider is also
    /// taken off the map with `Hidden`.
    RideLog {
        group: Uuid,
        entry: crate::api::RideLogEntry,
    },
    Pong,
}

// Voice frames: 48 kHz mono Opus, 20 ms each.
//   client -> server: seq u16 LE | opus
//   server -> client: sender uuid (16) | seq u16 LE | opus
pub const VOICE_RATE: u32 = 48_000;
pub const VOICE_FRAME: usize = 960;
pub const VOICE_UP_HEADER: usize = 2;
pub const VOICE_DOWN_HEADER: usize = 18;
/// Largest accepted uplink frame. 20 ms of speech at 32 kbit/s is about 80 bytes.
pub const VOICE_MAX_UP: usize = 700;

pub fn voice_down(sender: Uuid, up: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(16 + up.len());
    v.extend_from_slice(sender.as_bytes());
    v.extend_from_slice(up);
    v
}

pub fn parse_voice_down(b: &[u8]) -> Option<(Uuid, u16, &[u8])> {
    if b.len() <= VOICE_DOWN_HEADER {
        return None;
    }
    let id = Uuid::from_slice(&b[..16]).ok()?;
    Some((
        id,
        u16::from_le_bytes([b[16], b[17]]),
        &b[VOICE_DOWN_HEADER..],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_frame_round_trip() {
        let id = Uuid::from_u128(7);
        let up = [&5u16.to_le_bytes()[..], b"opus"].concat();
        let down = voice_down(id, &up);
        assert_eq!(parse_voice_down(&down), Some((id, 5, &b"opus"[..])));
        assert_eq!(parse_voice_down(&down[..18]), None);
    }

    #[test]
    fn flattened_pos_json() {
        let m: ClientMsg = serde_json::from_str(r#"{"t":"pos","lat":-6.2,"lng":106.8}"#).unwrap();
        assert!(matches!(m, ClientMsg::Pos(p) if p.lat == -6.2 && !p.mock));
    }
}
