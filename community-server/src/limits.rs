//! In-memory rate windows, replay cache and the daily IP salt. Nothing here is persisted.

use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};

pub const DAY: i64 = 86_400;

#[derive(Default)]
pub struct Limiter {
    salt_day: i64,
    salt: [u8; 32],
    /// Signed requests per key within the last minute.
    per_key: HashMap<String, VecDeque<i64>>,
    /// Accounts created per (day, ip hash).
    accounts: HashMap<(i64, String), u32>,
    /// Reports per (day, key).
    reports: HashMap<(i64, String), u32>,
    /// Uploads per (day, key).
    uploads: HashMap<(i64, String), u32>,
}

impl Limiter {
    /// `sha256(daily_salt || ip)` as hex. The salt is random per UTC day and kept in memory only.
    pub fn ip_hash(&mut self, ip: &str, now: i64) -> String {
        let day = now.div_euclid(DAY);
        if self.salt_day != day || self.salt == [0; 32] {
            self.salt_day = day;
            rand::rngs::OsRng.fill_bytes(&mut self.salt);
            self.accounts.retain(|(d, _), _| *d == day);
            self.uploads.retain(|(d, _), _| *d == day);
            self.reports.retain(|(d, _), _| *d == day);
        }
        let mut h = Sha256::new();
        h.update(self.salt);
        h.update(ip.as_bytes());
        data_encoding::HEXLOWER.encode(&h.finalize())
    }

    /// Count a signed request; false when the key is over `max` in the last 60 s.
    pub fn allow_request(&mut self, key: &str, now: i64, max: u32) -> bool {
        let q = self.per_key.entry(key.to_string()).or_default();
        while q.front().is_some_and(|t| *t <= now - 60) {
            q.pop_front();
        }
        if q.len() as u32 >= max {
            return false;
        }
        q.push_back(now);
        if self.per_key.len() > 10_000 {
            self.per_key.retain(|_, q| q.back().is_some_and(|t| *t > now - 60));
        }
        true
    }

    /// True while this ip hash may still create an account today (does not count).
    pub fn account_allowed(&self, ip_hash: &str, now: i64, max: u32) -> bool {
        self.accounts.get(&(now.div_euclid(DAY), ip_hash.to_string())).copied().unwrap_or(0) < max
    }

    /// Count one successful account creation for this ip hash.
    pub fn count_account(&mut self, ip_hash: &str, now: i64) {
        *self.accounts.entry((now.div_euclid(DAY), ip_hash.to_string())).or_default() += 1;
    }

    /// Count a report; false when this key is over `max` today.
    pub fn allow_report(&mut self, key: &str, now: i64, max: u32) -> bool {
        let n = self.reports.entry((now.div_euclid(DAY), key.to_string())).or_default();
        if *n >= max {
            return false;
        }
        *n += 1;
        true
    }

    pub fn uploads_today(&self, key: &str, now: i64) -> u32 {
        self.uploads.get(&(now.div_euclid(DAY), key.to_string())).copied().unwrap_or(0)
    }

    pub fn count_upload(&mut self, key: &str, now: i64) {
        *self.uploads.entry((now.div_euclid(DAY), key.to_string())).or_default() += 1;
    }
}

/// Signatures seen recently: a signature reused within the skew window is a replay.
#[derive(Default)]
pub struct ReplayCache {
    seen: HashMap<String, i64>,
}

impl ReplayCache {
    /// Record `sig` signed at `time`; false if it was already seen.
    pub fn check_and_insert(&mut self, sig: &str, time: i64, now: i64, window: i64) -> bool {
        // An entry whose time is older than the window can no longer pass the skew check.
        self.seen.retain(|_, t| *t + window >= now);
        if self.seen.contains_key(sig) {
            return false;
        }
        self.seen.insert(sig.to_string(), time);
        true
    }
}
