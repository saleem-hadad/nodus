//! The phones paired with this Mac (27 MOB-033): `<userData>/phones.json`
//! (0600), each with its token's SHA-256 and never the token, its name,
//! platform and Tailscale identity, and when it paired and was last seen.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use nodus_wire::{Platform, TailscaleIdentity};
use serde::{Deserialize, Serialize};

use crate::net::same_token;
use crate::store::{self, sha256_hex};

const PHONES_FILE: &str = "phones.json";
/// How often being seen is written down, at most, for each phone.
const SEEN_EVERY_MS: f64 = 60_000.0;

/// `phones.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PhonesFile {
    #[serde(default)]
    phones: Vec<PhoneRecord>,
}

/// One phone, as it's kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PhoneRecord {
    pub id: String,
    pub token_hash: String,
    pub name: String,
    pub platform: Platform,
    #[serde(default)]
    pub tailscale: Option<TailscaleIdentity>,
    pub paired_at: f64,
    pub last_seen_at: f64,
}

/// A paired phone, as Settings → Phones shows it (MOB-055).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    /// Its Tailscale user and machine, when it paired.
    pub tailscale: Option<TailscaleIdentity>,
    pub paired_at: f64,
    pub last_seen_at: f64,
    /// Whether it has a socket open now.
    pub connected: bool,
}

/// `phones.json`, read once and written whole on each change.
pub(crate) struct Book {
    file: PathBuf,
    phones: Mutex<Vec<PhoneRecord>>,
}

impl Book {
    /// The phones paired in `user_data`. A file that can't be read is
    /// logged and left alone, as no phones, so nothing gets in.
    pub(crate) fn open(user_data: &Path) -> Self {
        let file = user_data.join(PHONES_FILE);
        let phones = match store::read_json::<PhonesFile>(&file) {
            Ok(read) => read.phones,
            Err(err) => {
                tracing::warn!("[phones] {err}");
                Vec::new()
            }
        };
        Self {
            file,
            phones: Mutex::new(phones),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<PhoneRecord>> {
        self.phones.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, phones: &[PhoneRecord]) {
        let file = PhonesFile {
            phones: phones.to_vec(),
        };
        if let Err(err) = store::write_json(&self.file, &file) {
            tracing::warn!("[phones] {err}");
        }
    }

    pub(crate) fn all(&self) -> Vec<PhoneRecord> {
        self.lock().clone()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// The phone a token is, by its hash.
    pub(crate) fn by_token(&self, token: &str) -> Option<PhoneRecord> {
        let given = sha256_hex(token);
        self.lock()
            .iter()
            .find(|phone| same_token(&phone.token_hash, &given))
            .cloned()
    }

    /// Every phone's token hash, for the proof (SRV-030).
    pub(crate) fn token_hashes(&self) -> Vec<String> {
        self.lock().iter().map(|phone| phone.token_hash.clone()).collect()
    }

    pub(crate) fn add(&self, phone: PhoneRecord) {
        let mut phones = self.lock();
        phones.push(phone);
        self.save(&phones);
    }

    /// Forgets a phone, and gives it back.
    pub(crate) fn remove(&self, id: &str) -> Option<PhoneRecord> {
        let mut phones = self.lock();
        let at = phones.iter().position(|phone| phone.id == id)?;
        let removed = phones.remove(at);
        self.save(&phones);
        Some(removed)
    }

    /// The phone was seen now: written down once a minute at most.
    pub(crate) fn seen(&self, id: &str, now: f64) {
        let mut phones = self.lock();
        let Some(phone) = phones.iter_mut().find(|phone| phone.id == id) else {
            return;
        };
        if now - phone.last_seen_at < SEEN_EVERY_MS {
            return;
        }
        phone.last_seen_at = now;
        self.save(&phones);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(id: &str, token: &str) -> PhoneRecord {
        PhoneRecord {
            id: id.into(),
            token_hash: sha256_hex(token),
            name: format!("{id}'s iPhone"),
            platform: Platform::Iphone,
            tailscale: None,
            paired_at: 1000.0,
            last_seen_at: 1000.0,
        }
    }

    #[test]
    fn keeps_hashes_only_and_reads_them_back() {
        let dir = tempfile::tempdir().unwrap();
        let book = Book::open(dir.path());
        assert!(book.is_empty());
        book.add(phone("p1", "secret-token"));
        assert_eq!(book.by_token("secret-token").map(|p| p.id), Some("p1".into()));
        assert!(book.by_token("another").is_none());

        let text = std::fs::read_to_string(dir.path().join(PHONES_FILE)).unwrap();
        assert!(!text.contains("secret-token"), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(PHONES_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Seen within the minute isn't written; after it, it is.
        book.seen("p1", 30_000.0);
        assert_eq!(Book::open(dir.path()).all()[0].last_seen_at, 1000.0);
        book.seen("p1", 61_000.0);
        assert_eq!(Book::open(dir.path()).all()[0].last_seen_at, 61_000.0);

        assert_eq!(book.remove("p1").map(|p| p.id), Some("p1".into()));
        assert!(book.remove("p1").is_none());
        assert!(Book::open(dir.path()).is_empty());
    }
}
