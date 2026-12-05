//! Session tokens of the web Desk. A browser cannot put a header on a
//! WebSocket, so the page trades the PIN for a random token once
//! (`POST /api/login`) and passes the token in the address. Tokens live in
//! memory only: they die when the service restarts or the PIN changes. Pure,
//! with the clock passed in.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::net::ids;

/// How long a token is good for.
pub const LIFETIME: Duration = Duration::from_secs(30 * 24 * 3600);
/// The oldest token goes when there are more than this.
const MAX_TOKENS: usize = 64;

#[derive(Default)]
pub struct Tokens {
    expires: HashMap<String, Instant>,
}

impl Tokens {
    pub fn issue(&mut self, now: Instant) -> String {
        self.expires.retain(|_, until| *until > now);
        if self.expires.len() >= MAX_TOKENS
            && let Some(oldest) = self.expires.iter().min_by_key(|(_, until)| **until).map(|(t, _)| t.clone())
        {
            self.expires.remove(&oldest);
        }
        let token = ids::new_instance_id();
        self.expires.insert(token.clone(), now + LIFETIME);
        token
    }

    pub fn check(&self, token: &str, now: Instant) -> bool {
        // Compared in constant time against each: the set is tiny.
        self.expires.iter().fold(false, |found, (known, until)| found | (ids::same_secret(known, token) && *until > now))
    }

    /// The PIN changed: nobody who knew the old one stays in.
    pub fn clear(&mut self) {
        self.expires.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.expires.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_issued_token_is_good_until_it_expires() {
        let mut t = Tokens::default();
        let t0 = Instant::now();
        let a = t.issue(t0);
        assert_eq!(a.len(), 32);
        assert!(t.check(&a, t0));
        assert!(t.check(&a, t0 + LIFETIME - Duration::from_secs(1)));
        assert!(!t.check(&a, t0 + LIFETIME));
    }

    #[test]
    fn unknown_and_empty_tokens_are_refused_and_each_is_new() {
        let mut t = Tokens::default();
        let t0 = Instant::now();
        let (a, b) = (t.issue(t0), t.issue(t0));
        assert_ne!(a, b);
        assert!(!t.check("", t0));
        assert!(!t.check("nonsense", t0));
        assert!(!t.check(&a[..31], t0));
    }

    #[test]
    fn clearing_ends_every_session() {
        let mut t = Tokens::default();
        let t0 = Instant::now();
        let a = t.issue(t0);
        t.clear();
        assert!(!t.check(&a, t0));
    }

    #[test]
    fn the_oldest_token_makes_room() {
        let mut t = Tokens::default();
        let t0 = Instant::now();
        let first = t.issue(t0);
        for k in 1..=MAX_TOKENS as u64 {
            t.issue(t0 + Duration::from_secs(k));
        }
        assert_eq!(t.len(), MAX_TOKENS);
        assert!(!t.check(&first, t0 + Duration::from_secs(1)));
    }
}
