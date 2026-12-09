//! Pairing codes (27 MOB-012, MOB-021…MOB-024, MOB-028): a member's device
//! asks a server for one, or the Mac makes its own, and a phone redeems it
//! for a token of its own, so one scan on a Mac pairs a phone with the Mac
//! and with each of its servers.
//!
//! [`Codes`] are the same on both. A server keeps them in
//! `<data>/pairing.json` (0600), hashes only, as `setup.json` does; a Mac
//! keeps its own in memory (`phones`).
//!
//! - **A code** is 32 random bytes as base64url. It's single-use and dies
//!   10 minutes after it's made. A server's is bound to the member whose
//!   device asked for it. The device it makes is that member's; it dies
//!   with that member and with the device that asked (auth.rs checks both).
//! - **Redeeming** takes 10 tries an hour, right or wrong, as claiming the
//!   setup code does (SRV-060). Past that it doesn't look at the code.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nodus_wire::PairCode;
use serde::{Deserialize, Serialize};

use crate::net::same_token;
use crate::store::{self, sha256_hex};

const PAIRING_FILE: &str = "pairing.json";
/// How long a code lasts.
const CODE_MS: f64 = 10.0 * 60.0 * 1000.0;
/// Redeem tries a machine takes in an hour, right or wrong.
const TRIES_PER_HOUR: usize = 10;
const HOUR_MS: f64 = 60.0 * 60.0 * 1000.0;

/// The codes a machine made, each with what it's for (`B`), and the redeem
/// tries of the last hour: `pairing.json` on a server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Codes<B> {
    /// The codes not yet redeemed, nor dead when last looked at.
    #[serde(default = "Vec::new")]
    codes: Vec<KeptCode<B>>,
    /// When the redeem tries of the last hour came.
    #[serde(default)]
    tries: Vec<f64>,
}

impl<B> Default for Codes<B> {
    fn default() -> Self {
        Self {
            codes: Vec::new(),
            tries: Vec::new(),
        }
    }
}

/// A code, by its hash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeptCode<B> {
    hash: String,
    #[serde(flatten)]
    made_for: B,
    expires_at: f64,
}

/// What a server's code is for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Asker {
    /// The member whose device it makes.
    pub github_id: u64,
    /// The device that asked for it.
    pub device_id: String,
}

/// What redeeming a code came to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Redeem<B> {
    /// A live code, now used up: what it was for.
    Live(B),
    /// One that was made, but more than 10 minutes ago.
    Expired,
    /// Not a code this machine made, or one already used.
    Unknown,
    /// 10 tries in the last hour.
    TooMany,
}

impl<B> Codes<B> {
    /// A fresh code, for `made_for`.
    pub(crate) fn make(&mut self, made_for: B, now: f64) -> PairCode {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the system has randomness");
        let code = URL_SAFE_NO_PAD.encode(bytes);
        let expires_at = now + CODE_MS;
        self.codes.retain(|kept| kept.expires_at > now);
        self.codes.push(KeptCode {
            hash: sha256_hex(&code),
            made_for,
            expires_at,
        });
        PairCode { code, expires_at }
    }

    /// `POST /api/pair/redeem`: the code, once, counted as a try whatever
    /// it is. Whether that changed anything, and what it came to.
    pub(crate) fn redeem(&mut self, code: &str, now: f64) -> (bool, Redeem<B>) {
        self.tries.retain(|&at| now - at < HOUR_MS);
        if self.tries.len() >= TRIES_PER_HOUR {
            return (false, Redeem::TooMany);
        }
        self.tries.push(now);
        let given = sha256_hex(code);
        let found = self.codes.iter().position(|kept| same_token(&kept.hash, &given));
        let redeemed = match found {
            Some(at) => {
                let kept = self.codes.remove(at);
                if kept.expires_at > now {
                    Redeem::Live(kept.made_for)
                } else {
                    Redeem::Expired
                }
            }
            None => Redeem::Unknown,
        };
        self.codes.retain(|kept| kept.expires_at > now);
        (true, redeemed)
    }
}

/// A server's codes, in `<data>/pairing.json`, read on each use.
pub(crate) struct Pairing {
    file: PathBuf,
    /// One change to the file at a time, whole.
    changing: Mutex<()>,
}

impl Pairing {
    pub(crate) fn new(data: &Path) -> Self {
        Self {
            file: data.join(PAIRING_FILE),
            changing: Mutex::new(()),
        }
    }

    /// A fresh code for `github_id`'s device `device_id`.
    pub(crate) fn make(&self, github_id: u64, device_id: &str, now: f64) -> Result<PairCode, String> {
        let asker = Asker {
            github_id,
            device_id: device_id.to_owned(),
        };
        self.change(|file| (true, file.make(asker, now)))
    }

    /// [`Codes::redeem`], in the file.
    pub(crate) fn redeem(&self, code: &str, now: f64) -> Result<Redeem<Asker>, String> {
        self.change(|file| file.redeem(code, now))
    }

    /// Reads the file, lets `change` look and change it, and writes it back
    /// when `change` says it changed it.
    fn change<R>(&self, change: impl FnOnce(&mut Codes<Asker>) -> (bool, R)) -> Result<R, String> {
        let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut file: Codes<Asker> = store::read_json(&self.file)?;
        let (changed, result) = change(&mut file);
        if changed {
            store::write_json(&self.file, &file)?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_700_000_000_000.0;

    fn live<B: std::fmt::Debug>(redeemed: Redeem<B>) -> B {
        match redeemed {
            Redeem::Live(made_for) => made_for,
            other => panic!("not a live code: {other:?}"),
        }
    }

    #[test]
    fn a_code_is_redeemed_once_for_its_member() {
        let dir = tempfile::tempdir().unwrap();
        let pairing = Pairing::new(dir.path());
        let made = pairing.make(7, "studio", NOW).unwrap();
        assert_eq!(made.expires_at, NOW + CODE_MS);
        // 32 bytes as unpadded base64url.
        assert_eq!(made.code.len(), 43);
        assert!(
            made.code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "{}",
            made.code
        );
        assert_ne!(made.code, pairing.make(7, "studio", NOW).unwrap().code);

        let kept = live(pairing.redeem(&made.code, NOW + 1000.0).unwrap());
        assert_eq!((kept.github_id, kept.device_id.as_str()), (7, "studio"));
        assert_eq!(pairing.redeem(&made.code, NOW + 2000.0).unwrap(), Redeem::Unknown);
        assert_eq!(pairing.redeem("not-a-code", NOW).unwrap(), Redeem::Unknown);
        // Only hashes are kept, beside what each code is for.
        let file = std::fs::read_to_string(dir.path().join(PAIRING_FILE)).unwrap();
        assert!(!file.contains(&made.code), "{file}");
        let kept: serde_json::Value = serde_json::from_str(&file).unwrap();
        let fields: Vec<&str> = kept["codes"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(fields, ["hash", "githubId", "deviceId", "expiresAt"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(PAIRING_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_code_dies_ten_minutes_after_it_was_made() {
        let dir = tempfile::tempdir().unwrap();
        let pairing = Pairing::new(dir.path());
        let made = pairing.make(7, "studio", NOW).unwrap();
        live(pairing.redeem(&made.code, NOW + CODE_MS - 1.0).unwrap());
        let made = pairing.make(7, "studio", NOW).unwrap();
        assert_eq!(pairing.redeem(&made.code, NOW + CODE_MS).unwrap(), Redeem::Expired);
        // And it's gone.
        assert_eq!(pairing.redeem(&made.code, NOW).unwrap(), Redeem::Unknown);
        // A dead code is dropped once another is made.
        let dead = pairing.make(7, "studio", NOW).unwrap();
        pairing.make(7, "studio", NOW + CODE_MS).unwrap();
        assert_eq!(pairing.redeem(&dead.code, NOW).unwrap(), Redeem::Unknown);
    }

    #[test]
    fn takes_ten_tries_an_hour() {
        let dir = tempfile::tempdir().unwrap();
        let pairing = Pairing::new(dir.path());
        let made = pairing.make(7, "studio", NOW).unwrap();
        for i in 0..TRIES_PER_HOUR {
            assert_eq!(pairing.redeem("wrong", NOW + i as f64).unwrap(), Redeem::Unknown);
        }
        // The right code too, until the hour has passed.
        assert_eq!(pairing.redeem(&made.code, NOW + 60_000.0).unwrap(), Redeem::TooMany);
        let made = pairing.make(7, "studio", NOW + HOUR_MS).unwrap();
        live(pairing.redeem(&made.code, NOW + HOUR_MS).unwrap());
    }

    /// MOB-028: a Mac's codes, in memory, are the same codes, made for
    /// nothing but the Mac.
    #[test]
    fn a_macs_codes_work_the_same_in_memory() {
        let mut codes = Codes::<()>::default();
        let made = codes.make((), NOW);
        assert_eq!((made.code.len(), made.expires_at), (43, NOW + CODE_MS));
        assert_eq!(codes.redeem(&made.code, NOW + 1.0), (true, Redeem::Live(())));
        assert_eq!(codes.redeem(&made.code, NOW + 2.0), (true, Redeem::Unknown));
        let made = codes.make((), NOW);
        assert_eq!(codes.redeem(&made.code, NOW + CODE_MS).1, Redeem::Expired);
        for i in 0..TRIES_PER_HOUR - 3 {
            codes.redeem("wrong", NOW + i as f64);
        }
        assert_eq!(codes.redeem("wrong", NOW), (false, Redeem::TooMany));
    }
}
