//! Realtime state, all in memory: who is connected, where they are, and who is
//! in which intercom room. One process serves everyone, so no broker is needed.

use axum::extract::ws::Message;
use moto_shared::{
    geo::distance_m,
    ws::{LivePos, RiderPos, ServerMsg, VoicePeer, voice_down},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};
use tokio::sync::mpsc;
use uuid::Uuid;

pub type ConnId = u64;
/// A position older than this is no longer shown.
const POS_TTL_MS: i64 = 12 * 3600 * 1000;
pub const ROOM_MAX: usize = 24;
/// A riding phone that says nothing for this long is shown greyed out...
pub const STALE_MS: i64 = 8_000;
/// ...and after this long taken off the map, with a note in the ride log.
/// Checked every 2 s, so riders hear within 20 s.
pub const LOST_MS: i64 = 17_000;

struct Conn {
    user: Uuid,
    tx: mpsc::Sender<Message>,
}

struct Talker {
    conn: ConnId,
    name: String,
    muted: bool,
}

#[derive(Default)]
struct Inner {
    next: ConnId,
    conns: HashMap<ConnId, Conn>,
    by_user: HashMap<Uuid, HashSet<ConnId>>,
    /// group -> member -> shares position
    groups: HashMap<Uuid, HashMap<Uuid, bool>>,
    pos: HashMap<Uuid, RiderPos>,
    rooms: HashMap<Uuid, HashMap<Uuid, Talker>>,
    /// Last time each rider's phone said anything.
    heard: HashMap<Uuid, i64>,
    /// Riders shown greyed out, and those taken off the map while riding.
    stale: HashSet<Uuid>,
    lost: HashSet<Uuid>,
}

#[derive(Default)]
pub struct Hub(Mutex<Inner>);

fn text(m: &ServerMsg) -> Message {
    Message::Text(serde_json::to_string(m).expect("serializable").into())
}

impl Inner {
    fn to_user(&self, user: Uuid, m: &Message) {
        for c in self.by_user.get(&user).into_iter().flatten() {
            // A client that cannot keep up loses messages instead of memory;
            // it refetches state when it reconnects.
            let _ = self.conns[c].tx.try_send(m.clone());
        }
    }
    fn to_group(&self, group: Uuid, m: &Message) {
        for u in self.groups.get(&group).into_iter().flat_map(|g| g.keys()) {
            self.to_user(*u, m);
        }
    }
    /// Everyone sharing a group with `user` that `user` is visible to.
    fn audience(&self, user: Uuid) -> HashSet<Uuid> {
        self.groups
            .values()
            .filter(|g| g.get(&user) == Some(&true))
            .flat_map(|g| g.keys().copied())
            .chain([user])
            .collect()
    }
    fn announce_room(&self, group: Uuid) {
        let mut peers: Vec<VoicePeer> = self
            .rooms
            .get(&group)
            .into_iter()
            .flatten()
            .map(|(u, t)| VoicePeer {
                user: *u,
                name: t.name.clone(),
                muted: t.muted,
            })
            .collect();
        peers.sort_by(|a, b| a.name.cmp(&b.name));
        self.to_group(group, &text(&ServerMsg::Voice { group, peers }));
    }
    fn leave_rooms(&mut self, pred: impl Fn(Uuid, &Uuid, &Talker) -> bool) {
        let mut changed = vec![];
        for (g, room) in &mut self.rooms {
            let before = room.len();
            room.retain(|u, t| !pred(*g, u, t));
            if room.len() != before {
                changed.push(*g);
            }
        }
        for g in changed {
            self.announce_room(g);
        }
        self.rooms.retain(|_, r| !r.is_empty());
    }
}

impl Hub {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn connect(&self, user: Uuid, tx: mpsc::Sender<Message>) -> ConnId {
        let mut s = self.lock();
        s.next += 1;
        let id = s.next;
        s.conns.insert(id, Conn { user, tx });
        s.by_user.entry(user).or_default().insert(id);
        id
    }

    pub fn close(&self, id: ConnId) {
        let mut s = self.lock();
        if let Some(c) = s.conns.remove(&id)
            && let Some(set) = s.by_user.get_mut(&c.user)
        {
            set.remove(&id);
            if set.is_empty() {
                s.by_user.remove(&c.user);
            }
        }
        s.leave_rooms(|_, _, t| t.conn == id);
    }

    /// Drops every connection of a user, e.g. after a password change.
    pub fn disconnect(&self, user: Uuid) {
        let mut s = self.lock();
        for c in s.by_user.remove(&user).unwrap_or_default() {
            // Dropping the sender ends the socket task.
            s.conns.remove(&c);
        }
        s.pos.remove(&user);
        s.leave_rooms(|_, u, _| *u == user);
    }

    pub fn set_group(&self, group: Uuid, members: HashMap<Uuid, bool>) {
        let mut s = self.lock();
        let old = s.groups.get(&group).cloned().unwrap_or_default();
        let changed = text(&ServerMsg::GroupChanged { group });
        for u in old.keys().filter(|u| !members.contains_key(u)) {
            s.to_user(*u, &changed);
        }
        s.leave_rooms(|g, u, _| g == group && !members.contains_key(u));
        if members.is_empty() {
            s.groups.remove(&group);
        } else {
            s.groups.insert(group, members);
            s.to_group(group, &changed);
        }
    }

    pub fn is_member(&self, group: Uuid, user: Uuid) -> bool {
        self.lock()
            .groups
            .get(&group)
            .is_some_and(|g| g.contains_key(&user))
    }

    pub fn send_group(&self, group: Uuid, m: &ServerMsg) {
        self.lock().to_group(group, &text(m));
    }

    /// Returns false when the fix was refused.
    pub fn update_pos(&self, user: Uuid, pos: LivePos, trusted_device: bool, now: i64) -> bool {
        let mut s = self.lock();
        if pos.mock {
            // Better to vanish from the map than to show a made-up place.
            Self::hide_locked(&mut s, user);
            return false;
        }
        let jumped = s.pos.get(&user).is_some_and(|p| {
            let secs = ((now - p.at) as f64 / 1000.0).max(1.0);
            distance_m((p.pos.lat, p.pos.lng), (pos.lat, pos.lng)) > 110.0 * secs + 300.0
        });
        let rp = RiderPos {
            user,
            pos,
            at: now,
            verified: trusted_device && !jumped,
        };
        let m = text(&ServerMsg::Pos(rp.clone()));
        for u in s.audience(user) {
            s.to_user(u, &m);
        }
        s.pos.insert(user, rp);
        true
    }

    fn hide_locked(s: &mut Inner, user: Uuid) {
        if s.pos.remove(&user).is_some() {
            let m = text(&ServerMsg::Hidden { user });
            for u in s.audience(user) {
                s.to_user(u, &m);
            }
        }
    }

    pub fn hide(&self, user: Uuid) {
        Self::hide_locked(&mut self.lock(), user);
    }

    /// The phone of `user` said something. True when it had been lost.
    pub fn heard(&self, user: Uuid, now: i64) -> bool {
        let mut s = self.lock();
        s.heard.insert(user, now);
        s.stale.remove(&user);
        s.lost.remove(&user)
    }

    /// Groups that see `user` on their map.
    pub fn seen_by(&self, user: Uuid) -> Vec<Uuid> {
        self.lock()
            .groups
            .iter()
            .filter(|(_, m)| m.get(&user) == Some(&true))
            .map(|(g, _)| *g)
            .collect()
    }

    /// Run every few seconds. Riding phones that went quiet are greyed out,
    /// then taken off the map; returns those just taken off, with their last
    /// position.
    pub fn watch(&self, now: i64) -> Vec<RiderPos> {
        let mut s = self.lock();
        let quiet: Vec<(Uuid, i64)> = s
            .pos
            .values()
            .filter(|p| p.pos.riding)
            .map(|p| {
                (
                    p.user,
                    now - s.heard.get(&p.user).copied().unwrap_or(p.at).max(p.at),
                )
            })
            .collect();
        let mut gone = vec![];
        for (user, silent) in quiet {
            if silent >= LOST_MS {
                s.stale.remove(&user);
                s.lost.insert(user);
                gone.extend(s.pos.get(&user).cloned());
                Self::hide_locked(&mut s, user);
            } else if silent >= STALE_MS && s.stale.insert(user) {
                let m = text(&ServerMsg::Stale { user });
                for u in s.audience(user) {
                    s.to_user(u, &m);
                }
            }
        }
        gone
    }

    /// Last position of `user` as visible inside `group`.
    pub fn last_pos(&self, group: Uuid, user: Uuid, now: i64) -> Option<RiderPos> {
        let s = self.lock();
        if s.groups.get(&group)?.get(&user) != Some(&true) {
            return None;
        }
        s.pos
            .get(&user)
            .filter(|p| now - p.at < POS_TTL_MS)
            .cloned()
    }

    pub fn voice_join(&self, conn: ConnId, group: Uuid, name: String) -> bool {
        let mut s = self.lock();
        let Some(user) = s.conns.get(&conn).map(|c| c.user) else {
            return false;
        };
        if !s.groups.get(&group).is_some_and(|g| g.contains_key(&user)) {
            return false;
        }
        // One room at a time, on one device at a time.
        let others: HashSet<ConnId> = s
            .rooms
            .values()
            .filter_map(|r| r.get(&user))
            .map(|t| t.conn)
            .filter(|c| *c != conn)
            .collect();
        s.leave_rooms(|g, u, _| *u == user && g != group);
        for c in others {
            if let Some(c) = s.conns.get(&c) {
                let _ = c.tx.try_send(text(&ServerMsg::VoiceKicked));
            }
        }
        let room = s.rooms.entry(group).or_default();
        if room.len() >= ROOM_MAX && !room.contains_key(&user) {
            return false;
        }
        room.insert(
            user,
            Talker {
                conn,
                name,
                muted: false,
            },
        );
        s.announce_room(group);
        true
    }

    pub fn voice_leave(&self, conn: ConnId) {
        self.lock().leave_rooms(|_, _, t| t.conn == conn);
    }

    pub fn voice_mute(&self, conn: ConnId, muted: bool) {
        let mut s = self.lock();
        let mut changed = None;
        for (g, room) in &mut s.rooms {
            for t in room
                .values_mut()
                .filter(|t| t.conn == conn && t.muted != muted)
            {
                t.muted = muted;
                changed = Some(*g);
            }
        }
        if let Some(g) = changed {
            s.announce_room(g);
        }
    }

    /// Sends the current participants of every room the user can see.
    pub fn send_rooms(&self, user: Uuid) {
        let s = self.lock();
        for g in s
            .rooms
            .keys()
            .filter(|g| s.groups.get(g).is_some_and(|m| m.contains_key(&user)))
        {
            s.announce_room(*g);
        }
    }

    pub fn voice_frame(&self, conn: ConnId, frame: &[u8]) {
        let s = self.lock();
        for room in s.rooms.values() {
            let Some((user, _)) = room.iter().find(|(_, t)| t.conn == conn && !t.muted) else {
                continue;
            };
            let m = Message::Binary(voice_down(*user, frame).into());
            for t in room.values().filter(|t| t.conn != conn) {
                if let Some(c) = s.conns.get(&t.conn) {
                    let _ = c.tx.try_send(m.clone());
                }
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recv(rx: &mut mpsc::Receiver<Message>) -> Vec<Message> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }
    fn has_pos(ms: &[Message]) -> bool {
        ms.iter()
            .any(|m| matches!(m, Message::Text(t) if t.contains(r#""t":"pos""#)))
    }
    fn at(lat: f64) -> LivePos {
        LivePos {
            lat,
            lng: 106.8,
            ..Default::default()
        }
    }

    struct World {
        hub: Hub,
        group: Uuid,
        a: Uuid,
        b: Uuid,
        ca: ConnId,
        cb: ConnId,
        ra: mpsc::Receiver<Message>,
        rb: mpsc::Receiver<Message>,
        rc: mpsc::Receiver<Message>,
    }
    fn world(a_shares: bool) -> World {
        let hub = Hub::default();
        let [group, a, b, c] = std::array::from_fn(|_| Uuid::new_v4());
        hub.set_group(group, [(a, a_shares), (b, true)].into());
        let (ta, ra) = mpsc::channel(64);
        let (tb, rb) = mpsc::channel(64);
        let (tc, rc) = mpsc::channel(64);
        let (ca, cb) = (hub.connect(a, ta), hub.connect(b, tb));
        hub.connect(c, tc);
        World {
            hub,
            group,
            a,
            b,
            ca,
            cb,
            ra,
            rb,
            rc,
        }
    }

    #[test]
    fn position_reaches_group_only() {
        let mut w = world(true);
        assert!(w.hub.update_pos(w.a, at(-6.2), true, 1000));
        assert!(has_pos(&recv(&mut w.rb)));
        assert!(recv(&mut w.rc).is_empty());
        assert!(w.hub.last_pos(w.group, w.a, 2000).unwrap().verified);
    }

    #[test]
    fn hidden_member_stays_hidden() {
        let mut w = world(false);
        w.hub.update_pos(w.a, at(-6.2), true, 1000);
        assert!(!has_pos(&recv(&mut w.rb)));
        assert!(w.hub.last_pos(w.group, w.a, 2000).is_none());
    }

    #[test]
    fn mock_location_removes_rider_from_map() {
        let mut w = world(true);
        w.hub.update_pos(w.a, at(-6.2), true, 1000);
        recv(&mut w.rb);
        assert!(!w.hub.update_pos(
            w.a,
            LivePos {
                mock: true,
                ..at(-8.0)
            },
            true,
            2000
        ));
        assert!(!has_pos(&recv(&mut w.rb)));
        assert!(w.hub.last_pos(w.group, w.a, 2000).is_none());
    }

    #[test]
    fn jump_loses_verified_mark() {
        let w = world(true);
        w.hub.update_pos(w.a, at(-6.2), true, 1000);
        w.hub.update_pos(w.a, at(-7.2), true, 2000);
        assert!(!w.hub.last_pos(w.group, w.a, 2000).unwrap().verified);
    }

    fn riding(lat: f64) -> LivePos {
        LivePos {
            riding: true,
            ..at(lat)
        }
    }

    #[test]
    fn a_quiet_riding_phone_goes_grey_then_off_the_map() {
        let mut w = world(true);
        w.hub.update_pos(w.a, riding(-6.2), true, 1000);
        w.hub.heard(w.a, 1000);
        recv(&mut w.rb);
        assert!(w.hub.watch(1000 + STALE_MS - 1).is_empty());
        assert!(recv(&mut w.rb).is_empty());
        assert!(w.hub.watch(1000 + STALE_MS).is_empty());
        assert!(matches!(&recv(&mut w.rb)[..], [Message::Text(t)] if t.contains(r#""t":"stale""#)));
        // Greyed out once only.
        w.hub.watch(1000 + STALE_MS + 2000);
        assert!(recv(&mut w.rb).is_empty());
        let gone = w.hub.watch(1000 + LOST_MS);
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].user, w.a);
        assert!(
            matches!(&recv(&mut w.rb)[..], [Message::Text(t)] if t.contains(r#""t":"hidden""#))
        );
        assert!(w.hub.last_pos(w.group, w.a, 30_000).is_none());
        assert!(w.hub.watch(60_000).is_empty());
        // Back again.
        assert!(w.hub.heard(w.a, 70_000));
        assert!(!w.hub.heard(w.a, 71_000));
        assert_eq!(w.hub.seen_by(w.a), vec![w.group]);
    }

    #[test]
    fn a_quiet_phone_not_riding_is_left_alone() {
        let mut w = world(true);
        w.hub.update_pos(w.a, at(-6.2), true, 1000);
        recv(&mut w.rb);
        assert!(w.hub.watch(1000 + LOST_MS * 10).is_empty());
        assert!(recv(&mut w.rb).is_empty());
    }

    #[test]
    fn voice_goes_to_the_others_in_the_room() {
        let mut w = world(true);
        assert!(w.hub.voice_join(w.ca, w.group, "A".into()));
        assert!(w.hub.voice_join(w.cb, w.group, "B".into()));
        recv(&mut w.ra);
        recv(&mut w.rb);
        w.hub.voice_frame(w.ca, &[1, 0, 9]);
        assert!(matches!(&recv(&mut w.rb)[..], [Message::Binary(b)] if b[..16] == *w.a.as_bytes()));
        assert!(recv(&mut w.ra).is_empty());
        w.hub.voice_mute(w.ca, true);
        recv(&mut w.rb);
        w.hub.voice_frame(w.ca, &[2, 0, 9]);
        assert!(recv(&mut w.rb).is_empty());
    }

    #[test]
    fn outsider_cannot_join_voice_and_removed_member_is_dropped() {
        let mut w = world(true);
        assert!(!w.hub.voice_join(3, w.group, "C".into()));
        w.hub.voice_join(w.ca, w.group, "A".into());
        w.hub.voice_join(w.cb, w.group, "B".into());
        w.hub.set_group(w.group, [(w.a, true)].into());
        recv(&mut w.rb);
        w.hub.voice_frame(w.ca, &[1, 0, 9]);
        assert!(recv(&mut w.rb).is_empty());
        assert!(!w.hub.is_member(w.group, w.b));
    }
}
