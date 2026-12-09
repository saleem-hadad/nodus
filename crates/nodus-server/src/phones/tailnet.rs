//! Who is at a phone's address (27 MOB-034): only the Mac's own Tailscale
//! user gets in, never a tagged machine or someone else's device, whatever
//! token it has.

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use nodus_wire::TailscaleIdentity;
use serde_json::Value;

use crate::net::tailscale;

/// How long what whois said of an address holds.
const WHOIS_FOR: Duration = Duration::from_secs(60);

/// A peer's identity when it may reach the Mac, else why not.
pub(crate) type Said = Result<Option<TailscaleIdentity>, String>;

pub(crate) type Checking<'a> = Pin<Box<dyn Future<Output = Said> + Send + 'a>>;

/// Says whether a peer may reach the Mac, and who it is on the tailnet.
pub(crate) trait Peers: Send + Sync + 'static {
    /// Its identity when it's the Mac's own user (none for loopback in a
    /// debug build, MOB-048), else why not.
    fn check(&self, peer: IpAddr) -> Checking<'_>;
}

/// Tailscale's own answer: `tailscale status` for the Mac's user,
/// `tailscale whois` for the peer's.
#[derive(Default)]
pub(crate) struct Tailnet {
    seen: Mutex<HashMap<IpAddr, (Instant, Said)>>,
}

impl Peers for Tailnet {
    fn check(&self, peer: IpAddr) -> Checking<'_> {
        Box::pin(async move {
            // MOB-048: tests and the driver reach a debug build on loopback.
            if cfg!(debug_assertions) && peer.is_loopback() {
                return Ok(None);
            }
            if let Some((at, said)) = self.seen.lock().unwrap_or_else(PoisonError::into_inner).get(&peer)
                && at.elapsed() < WHOIS_FOR
            {
                return said.clone();
            }
            let said = ask(peer).await;
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            seen.retain(|_, (at, _)| at.elapsed() < WHOIS_FOR);
            seen.insert(peer, (Instant::now(), said.clone()));
            said
        })
    }
}

/// Asks Tailscale who the Mac's user is, and who is at `peer`.
async fn ask(peer: IpAddr) -> Said {
    let peer = peer.to_string();
    let (status_args, whois_args) = (["status", "--json"], ["whois", "--json", peer.as_str()]);
    let (status, whois) = tokio::join!(tailscale(&status_args), tailscale(&whois_args));
    let me = status
        .as_deref()
        .and_then(own_user)
        .ok_or_else(|| "Tailscale isn't running on this Mac".to_owned())?;
    let whois = whois.ok_or_else(|| "Tailscale doesn't know that address".to_owned())?;
    same_user(me, &whois).map(Some)
}

/// `Self.UserID` in `tailscale status --json`.
fn own_user(status: &str) -> Option<u64> {
    let status: Value = serde_json::from_str(status).ok()?;
    status["Self"]["UserID"].as_u64()
}

/// The peer in `tailscale whois --json`, when it's `me`'s and untagged.
fn same_user(me: u64, whois: &str) -> Result<TailscaleIdentity, String> {
    let found: Value = serde_json::from_str(whois).map_err(|_| "Tailscale's answer can't be read".to_owned())?;
    let tagged = found["Node"]["Tags"].as_array().is_some_and(|tags| !tags.is_empty());
    if tagged {
        return Err("a tagged machine, not a person's".to_owned());
    }
    if found["UserProfile"]["ID"].as_u64() != Some(me) {
        return Err("not this Mac's Tailscale user".to_owned());
    }
    let text = |value: &Value| value.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    Ok(TailscaleIdentity {
        user: text(&found["UserProfile"]["LoginName"]),
        node: text(&found["Node"]["ComputedName"]).or_else(|| text(&found["Node"]["Name"])),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: u64 = 5_213_046_100_318_564;

    fn whois(user: u64, tags: &str) -> String {
        format!(
            r#"{{"Node":{{"ID":1,"Name":"phone.tail1234.ts.net.","ComputedName":"phone","Tags":{tags},"User":{user}}},
               "UserProfile":{{"ID":{user},"LoginName":"me@example.com","DisplayName":"Me"}}}}"#
        )
    }

    #[test]
    fn only_the_macs_own_user_gets_in() {
        assert_eq!(own_user(&format!(r#"{{"Self":{{"UserID":{ME}}}}}"#)), Some(ME));
        assert_eq!(own_user(r#"{"Self":{}}"#), None);
        assert_eq!(
            same_user(ME, &whois(ME, "null")).unwrap(),
            TailscaleIdentity {
                user: Some("me@example.com".into()),
                node: Some("phone".into()),
            }
        );
        assert_eq!(
            same_user(ME, &whois(ME + 1, "null")).unwrap_err(),
            "not this Mac's Tailscale user"
        );
        // A tagged machine is the tailnet's, not a person's.
        assert!(
            same_user(ME, &whois(ME, r#"["tag:nodus"]"#))
                .unwrap_err()
                .contains("tagged")
        );
        assert!(same_user(ME, "not json").is_err());
    }

    #[tokio::test]
    async fn a_debug_build_lets_loopback_in() {
        assert_eq!(Tailnet::default().check("127.0.0.1".parse().unwrap()).await, Ok(None));
    }
}
