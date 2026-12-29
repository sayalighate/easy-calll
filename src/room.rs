//! Room identity, scheduling and in-memory room storage.
//!
//! All time-dependent functions take `now` (unix seconds) as a parameter so
//! they are deterministic and easy to test.

use rand::Rng;
use std::collections::HashMap;

/// Length of a room id.
pub const ID_LEN: usize = 10;
/// Length of the secret host key.
pub const HOST_KEY_LEN: usize = 24;
/// A room lives this long after its start time (or creation if unscheduled).
pub const DEFAULT_TTL_SECS: u64 = 24 * 60 * 60;
/// Rooms can be scheduled at most this far ahead.
pub const MAX_SCHEDULE_AHEAD_SECS: u64 = 30 * 24 * 60 * 60;
/// Small allowance for client clocks that run slightly behind.
pub const PAST_GRACE_SECS: u64 = 5 * 60;
/// Guests may join this long before the scheduled start.
pub const EARLY_JOIN_SECS: u64 = 5 * 60;
/// Maximum title length in characters.
pub const MAX_TITLE_CHARS: usize = 80;
/// Default cap on live rooms, to bound memory use.
pub const DEFAULT_MAX_ROOMS: usize = 10_000;

/// Lowercase letters and digits without look-alikes (no i, l, o, 0, 1).
const ID_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
const KEY_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

fn random_string<R: Rng>(rng: &mut R, alphabet: &[u8], len: usize) -> String {
    (0..len)
        .map(|_| alphabet[rng.gen_range(0..alphabet.len())] as char)
        .collect()
}

/// Generate a random room id.
pub fn generate_id<R: Rng>(rng: &mut R) -> String {
    random_string(rng, ID_ALPHABET, ID_LEN)
}

/// Generate a random secret host key.
pub fn generate_host_key<R: Rng>(rng: &mut R) -> String {
    random_string(rng, KEY_ALPHABET, HOST_KEY_LEN)
}

/// Turn user input (any case, with spaces or dashes) into a canonical id.
/// Returns `None` if the result is not a valid id.
pub fn normalize_id(input: &str) -> Option<String> {
    let id: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let valid = id.len() == ID_LEN && id.bytes().all(|b| ID_ALPHABET.contains(&b));
    valid.then_some(id)
}

/// Compare two secrets without early exit on the first mismatch.
pub fn secrets_match(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Trim a title, drop control characters, and enforce the length limit.
/// An empty title becomes `None`.
pub fn clean_title(input: Option<&str>) -> Result<Option<String>, RoomError> {
    let Some(raw) = input else { return Ok(None) };
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return Ok(None);
    }
    if cleaned.chars().count() > MAX_TITLE_CHARS {
        return Err(RoomError::Invalid("title too long"));
    }
    Ok(Some(cleaned.to_string()))
}

/// Check a requested start time against `now`.
pub fn check_start(starts_at: Option<u64>, now: u64) -> Result<Option<u64>, RoomError> {
    match starts_at {
        None => Ok(None),
        Some(t) if t + PAST_GRACE_SECS < now => {
            Err(RoomError::Invalid("start time is in the past"))
        }
        Some(t) if t > now + MAX_SCHEDULE_AHEAD_SECS => {
            Err(RoomError::Invalid("start time is too far ahead"))
        }
        Some(t) => Ok(Some(t)),
    }
}

fn expiry(starts_at: Option<u64>, now: u64) -> u64 {
    starts_at.unwrap_or(now).max(now) + DEFAULT_TTL_SECS
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub id: String,
    pub host_key: String,
    pub title: Option<String>,
    pub starts_at: Option<u64>,
    pub created_at: u64,
    pub expires_at: u64,
}

impl Room {
    /// Whether guests may join at `now`. Unscheduled rooms are always open.
    pub fn is_open(&self, now: u64) -> bool {
        self.starts_at.is_none_or(|s| now + EARLY_JOIN_SECS >= s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomError {
    NotFound,
    Forbidden,
    Full,
    Invalid(&'static str),
}

/// What a caller asks for when creating or rescheduling a room.
#[derive(Debug, Default, Clone)]
pub struct RoomRequest<'a> {
    pub title: Option<&'a str>,
    pub starts_at: Option<u64>,
}

pub struct RoomStore {
    rooms: HashMap<String, Room>,
    max_rooms: usize,
}

impl Default for RoomStore {
    fn default() -> Self {
        Self::with_limit(DEFAULT_MAX_ROOMS)
    }
}

impl RoomStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_limit(max_rooms: usize) -> Self {
        Self {
            rooms: HashMap::new(),
            max_rooms,
        }
    }

    /// Create a room with a fresh unique id.
    pub fn create<R: Rng>(
        &mut self,
        rng: &mut R,
        req: RoomRequest<'_>,
        now: u64,
    ) -> Result<Room, RoomError> {
        let title = clean_title(req.title)?;
        let starts_at = check_start(req.starts_at, now)?;
        if self.rooms.len() >= self.max_rooms {
            self.purge_expired(now);
            if self.rooms.len() >= self.max_rooms {
                return Err(RoomError::Full);
            }
        }
        let id = loop {
            let id = generate_id(rng);
            if !self.rooms.contains_key(&id) {
                break id;
            }
        };
        let room = Room {
            id: id.clone(),
            host_key: generate_host_key(rng),
            title,
            starts_at,
            created_at: now,
            expires_at: expiry(starts_at, now),
        };
        self.rooms.insert(id, room.clone());
        Ok(room)
    }

    /// Look up a live room. Expired rooms are treated as missing.
    pub fn get(&self, id: &str, now: u64) -> Option<&Room> {
        self.rooms.get(id).filter(|r| r.expires_at > now)
    }

    fn get_as_host(&mut self, id: &str, host_key: &str, now: u64) -> Result<&mut Room, RoomError> {
        let room = self
            .rooms
            .get_mut(id)
            .filter(|r| r.expires_at > now)
            .ok_or(RoomError::NotFound)?;
        if !secrets_match(&room.host_key, host_key) {
            return Err(RoomError::Forbidden);
        }
        Ok(room)
    }

    /// Change title and start time; only the host may do so.
    pub fn reschedule(
        &mut self,
        id: &str,
        host_key: &str,
        req: RoomRequest<'_>,
        now: u64,
    ) -> Result<Room, RoomError> {
        let room = self.get_as_host(id, host_key, now)?;
        let title = clean_title(req.title)?;
        let starts_at = check_start(req.starts_at, now)?;
        room.title = title;
        room.starts_at = starts_at;
        room.expires_at = expiry(starts_at, now);
        Ok(room.clone())
    }

    /// Delete a room; only the host may do so.
    pub fn remove(&mut self, id: &str, host_key: &str, now: u64) -> Result<(), RoomError> {
        self.get_as_host(id, host_key, now)?;
        self.rooms.remove(id);
        Ok(())
    }

    /// Drop expired rooms. Returns how many were removed.
    pub fn purge_expired(&mut self, now: u64) -> usize {
        let before = self.rooms.len();
        self.rooms.retain(|_, r| r.expires_at > now);
        before - self.rooms.len()
    }

    pub fn len(&self) -> usize {
        self.rooms.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rooms.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    const NOW: u64 = 1_000_000;

    fn rng() -> StdRng {
        StdRng::seed_from_u64(42)
    }

    fn plain() -> RoomRequest<'static> {
        RoomRequest::default()
    }

    fn at(starts_at: u64) -> RoomRequest<'static> {
        RoomRequest {
            title: None,
            starts_at: Some(starts_at),
        }
    }

    // ---- ids and keys ----

    #[test]
    fn id_has_expected_length_and_alphabet() {
        let id = generate_id(&mut rng());
        assert_eq!(id.len(), ID_LEN);
        assert!(id.bytes().all(|b| ID_ALPHABET.contains(&b)));
    }

    #[test]
    fn ids_avoid_lookalike_characters() {
        let mut r = rng();
        for _ in 0..500 {
            let id = generate_id(&mut r);
            assert!(!id.contains(['i', 'l', 'o', '0', '1']));
        }
    }

    #[test]
    fn host_key_has_expected_length() {
        assert_eq!(generate_host_key(&mut rng()).len(), HOST_KEY_LEN);
    }

    #[test]
    fn normalize_accepts_case_spaces_and_dashes() {
        assert_eq!(normalize_id("ABCDE-fghjk").as_deref(), Some("abcdefghjk"));
        assert_eq!(normalize_id(" abcde fghjk ").as_deref(), Some("abcdefghjk"));
    }

    #[test]
    fn normalize_rejects_bad_input() {
        assert_eq!(normalize_id(""), None);
        assert_eq!(normalize_id("short"), None);
        assert_eq!(normalize_id("abcdefghjkm"), None); // too long
        assert_eq!(normalize_id("abcdefghi0"), None); // forbidden chars
        assert_eq!(normalize_id("abcdefgh/."), None);
    }

    #[test]
    fn secrets_match_compares_exactly() {
        assert!(secrets_match("abc", "abc"));
        assert!(!secrets_match("abc", "abd"));
        assert!(!secrets_match("abc", "abcd"));
    }

    // ---- title and start validation ----

    #[test]
    fn title_is_trimmed_and_cleaned() {
        assert_eq!(
            clean_title(Some("  Team sync \n")).unwrap().as_deref(),
            Some("Team sync")
        );
        assert_eq!(clean_title(Some("a\u{0}b")).unwrap().as_deref(), Some("ab"));
    }

    #[test]
    fn empty_title_becomes_none() {
        assert_eq!(clean_title(None).unwrap(), None);
        assert_eq!(clean_title(Some("   ")).unwrap(), None);
    }

    #[test]
    fn title_length_is_counted_in_characters() {
        let ok = "é".repeat(MAX_TITLE_CHARS);
        assert!(clean_title(Some(&ok)).is_ok());
        let long = "a".repeat(MAX_TITLE_CHARS + 1);
        assert_eq!(
            clean_title(Some(&long)),
            Err(RoomError::Invalid("title too long"))
        );
    }

    #[test]
    fn start_in_past_is_rejected_beyond_grace() {
        assert!(check_start(Some(NOW - PAST_GRACE_SECS), NOW).is_ok());
        assert!(check_start(Some(NOW - PAST_GRACE_SECS - 1), NOW).is_err());
    }

    #[test]
    fn start_too_far_ahead_is_rejected() {
        assert!(check_start(Some(NOW + MAX_SCHEDULE_AHEAD_SECS), NOW).is_ok());
        assert!(check_start(Some(NOW + MAX_SCHEDULE_AHEAD_SECS + 1), NOW).is_err());
    }

    // ---- store ----

    #[test]
    fn create_then_get() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), plain(), NOW).unwrap();
        assert_eq!(room.created_at, NOW);
        assert_eq!(room.expires_at, NOW + DEFAULT_TTL_SECS);
        assert_eq!(room.starts_at, None);
        assert_eq!(s.get(&room.id, NOW + 1), Some(&room));
    }

    #[test]
    fn get_unknown_is_none() {
        assert!(RoomStore::new().get("abcdefghjk", NOW).is_none());
    }

    #[test]
    fn expired_room_is_not_returned() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), plain(), NOW).unwrap();
        assert!(s.get(&room.id, NOW + DEFAULT_TTL_SECS - 1).is_some());
        assert!(s.get(&room.id, NOW + DEFAULT_TTL_SECS).is_none());
    }

    #[test]
    fn created_rooms_have_distinct_ids() {
        let mut s = RoomStore::new();
        let mut r = rng();
        let a = s.create(&mut r, plain(), NOW).unwrap().id;
        let b = s.create(&mut r, plain(), NOW).unwrap().id;
        assert_ne!(a, b);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn scheduled_room_expires_relative_to_start() {
        let mut s = RoomStore::new();
        let start = NOW + 3600;
        let room = s.create(&mut rng(), at(start), NOW).unwrap();
        assert_eq!(room.starts_at, Some(start));
        assert_eq!(room.expires_at, start + DEFAULT_TTL_SECS);
    }

    #[test]
    fn create_rejects_invalid_schedule_without_storing() {
        let mut s = RoomStore::new();
        let err = s.create(&mut rng(), at(NOW + MAX_SCHEDULE_AHEAD_SECS + 1), NOW);
        assert!(matches!(err, Err(RoomError::Invalid(_))));
        assert!(s.is_empty());
    }

    #[test]
    fn create_stores_clean_title() {
        let mut s = RoomStore::new();
        let req = RoomRequest {
            title: Some("  Standup "),
            starts_at: None,
        };
        let room = s.create(&mut rng(), req, NOW).unwrap();
        assert_eq!(room.title.as_deref(), Some("Standup"));
    }

    #[test]
    fn unscheduled_room_is_always_open() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), plain(), NOW).unwrap();
        assert!(room.is_open(NOW));
    }

    #[test]
    fn scheduled_room_opens_shortly_before_start() {
        let mut s = RoomStore::new();
        let start = NOW + 3600;
        let room = s.create(&mut rng(), at(start), NOW).unwrap();
        assert!(!room.is_open(start - EARLY_JOIN_SECS - 1));
        assert!(room.is_open(start - EARLY_JOIN_SECS));
        assert!(room.is_open(start + 10));
    }

    #[test]
    fn store_limit_returns_full() {
        let mut s = RoomStore::with_limit(2);
        let mut r = rng();
        s.create(&mut r, plain(), NOW).unwrap();
        s.create(&mut r, plain(), NOW).unwrap();
        assert_eq!(s.create(&mut r, plain(), NOW), Err(RoomError::Full));
    }

    #[test]
    fn store_limit_frees_space_from_expired_rooms() {
        let mut s = RoomStore::with_limit(1);
        let mut r = rng();
        s.create(&mut r, plain(), NOW).unwrap();
        let later = NOW + DEFAULT_TTL_SECS;
        assert!(s.create(&mut r, plain(), later).is_ok());
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn reschedule_updates_room_for_host() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), plain(), NOW).unwrap();
        let start = NOW + 7200;
        let req = RoomRequest {
            title: Some("Moved"),
            starts_at: Some(start),
        };
        let updated = s.reschedule(&room.id, &room.host_key, req, NOW).unwrap();
        assert_eq!(updated.starts_at, Some(start));
        assert_eq!(updated.title.as_deref(), Some("Moved"));
        assert_eq!(updated.expires_at, start + DEFAULT_TTL_SECS);
        assert_eq!(s.get(&room.id, NOW), Some(&updated));
    }

    #[test]
    fn reschedule_requires_host_key() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), plain(), NOW).unwrap();
        let res = s.reschedule(&room.id, "wrong", at(NOW + 60), NOW);
        assert_eq!(res, Err(RoomError::Forbidden));
        assert_eq!(s.get(&room.id, NOW).unwrap().starts_at, None);
    }

    #[test]
    fn reschedule_rejects_invalid_time_and_keeps_old_value() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), at(NOW + 60), NOW).unwrap();
        let res = s.reschedule(&room.id, &room.host_key, at(1), NOW);
        assert!(matches!(res, Err(RoomError::Invalid(_))));
        assert_eq!(s.get(&room.id, NOW).unwrap().starts_at, Some(NOW + 60));
    }

    #[test]
    fn reschedule_unknown_is_not_found() {
        let mut s = RoomStore::new();
        let res = s.reschedule("abcdefghjk", "k", plain(), NOW);
        assert_eq!(res, Err(RoomError::NotFound));
    }

    #[test]
    fn remove_requires_host_key() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), plain(), NOW).unwrap();
        assert_eq!(s.remove(&room.id, "wrong", NOW), Err(RoomError::Forbidden));
        assert!(s.get(&room.id, NOW).is_some());
        assert_eq!(s.remove(&room.id, &room.host_key, NOW), Ok(()));
        assert!(s.get(&room.id, NOW).is_none());
    }

    #[test]
    fn remove_unknown_is_not_found() {
        let mut s = RoomStore::new();
        assert_eq!(s.remove("abcdefghjk", "k", NOW), Err(RoomError::NotFound));
    }

    #[test]
    fn purge_removes_only_expired() {
        let mut s = RoomStore::new();
        let mut r = rng();
        s.create(&mut r, plain(), NOW).unwrap();
        let later = NOW + DEFAULT_TTL_SECS;
        let live = s.create(&mut r, plain(), later).unwrap();
        assert_eq!(s.purge_expired(later), 1);
        assert_eq!(s.len(), 1);
        assert!(s.get(&live.id, later).is_some());
    }
}
