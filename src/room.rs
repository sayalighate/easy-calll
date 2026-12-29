//! Room identity and in-memory room storage.
//!
//! All time-dependent functions take `now` (unix seconds) as a parameter so
//! they are deterministic and easy to test.

use rand::Rng;
use std::collections::HashMap;

/// Length of a room id.
pub const ID_LEN: usize = 10;
/// Length of the secret host key.
pub const HOST_KEY_LEN: usize = 24;
/// Rooms with no schedule live this long after creation.
pub const DEFAULT_TTL_SECS: u64 = 24 * 60 * 60;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub id: String,
    pub host_key: String,
    pub created_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RoomError {
    NotFound,
    Forbidden,
}

#[derive(Default)]
pub struct RoomStore {
    rooms: HashMap<String, Room>,
}

impl RoomStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a room with a fresh unique id.
    pub fn create<R: Rng>(&mut self, rng: &mut R, now: u64) -> Room {
        let id = loop {
            let id = generate_id(rng);
            if !self.rooms.contains_key(&id) {
                break id;
            }
        };
        let room = Room {
            id: id.clone(),
            host_key: generate_host_key(rng),
            created_at: now,
            expires_at: now + DEFAULT_TTL_SECS,
        };
        self.rooms.insert(id, room.clone());
        room
    }

    /// Look up a live room. Expired rooms are treated as missing.
    pub fn get(&self, id: &str, now: u64) -> Option<&Room> {
        self.rooms.get(id).filter(|r| r.expires_at > now)
    }

    /// Delete a room; only the holder of the host key may do so.
    pub fn remove(&mut self, id: &str, host_key: &str, now: u64) -> Result<(), RoomError> {
        let room = self.get(id, now).ok_or(RoomError::NotFound)?;
        if !secrets_match(&room.host_key, host_key) {
            return Err(RoomError::Forbidden);
        }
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

    fn rng() -> StdRng {
        StdRng::seed_from_u64(42)
    }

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

    #[test]
    fn create_then_get() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), 100);
        assert_eq!(room.created_at, 100);
        assert_eq!(room.expires_at, 100 + DEFAULT_TTL_SECS);
        assert_eq!(s.get(&room.id, 101), Some(&room));
    }

    #[test]
    fn get_unknown_is_none() {
        assert!(RoomStore::new().get("abcdefghjk", 0).is_none());
    }

    #[test]
    fn expired_room_is_not_returned() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), 0);
        assert!(s.get(&room.id, DEFAULT_TTL_SECS - 1).is_some());
        assert!(s.get(&room.id, DEFAULT_TTL_SECS).is_none());
    }

    #[test]
    fn created_rooms_have_distinct_ids() {
        let mut s = RoomStore::new();
        let mut r = rng();
        let a = s.create(&mut r, 0).id;
        let b = s.create(&mut r, 0).id;
        assert_ne!(a, b);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn remove_requires_host_key() {
        let mut s = RoomStore::new();
        let room = s.create(&mut rng(), 0);
        assert_eq!(s.remove(&room.id, "wrong", 1), Err(RoomError::Forbidden));
        assert!(s.get(&room.id, 1).is_some());
        assert_eq!(s.remove(&room.id, &room.host_key, 1), Ok(()));
        assert!(s.get(&room.id, 1).is_none());
    }

    #[test]
    fn remove_unknown_is_not_found() {
        let mut s = RoomStore::new();
        assert_eq!(s.remove("abcdefghjk", "k", 0), Err(RoomError::NotFound));
    }

    #[test]
    fn purge_removes_only_expired() {
        let mut s = RoomStore::new();
        let mut r = rng();
        s.create(&mut r, 0);
        let live = s.create(&mut r, DEFAULT_TTL_SECS);
        assert_eq!(s.purge_expired(DEFAULT_TTL_SECS), 1);
        assert_eq!(s.len(), 1);
        assert!(s.get(&live.id, DEFAULT_TTL_SECS).is_some());
    }
}
