//! Pairing the phone (27 MOB-010…MOB-020): reading the link the Mac's QR
//! holds, and redeeming its code with each machine it names, for a device
//! token of the phone's own.
//!
//! The link is `nodus_wire::PairLink`, the one the Mac writes (MOB-011), and
//! redeeming is `nodus_wire::client::redeem` after the machine's hello
//! (MOB-014). Keeping the tokens is the app's: the iOS Keychain (MOB-018).

use std::time::Duration;

use nodus_wire::client::{self, ConnectError};
use nodus_wire::{PROTOCOL, PairLink, PairMachine, Platform};

/// How long a machine has to answer its hello, and then the redeem. A phone
/// without Tailscale gets no answer at all from a tailnet address, so this is
/// how it learns nothing can be reached (MOB-017).
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

/// What a machine that speaks another protocol says (SRV-027), as the
/// machines list words it.
pub const ANOTHER_VERSION: &str = "It runs another version of Nodus";

/// One machine a pairing link names, with its code.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PairTarget {
    /// `http://<address>:<port>`.
    pub url: String,
    /// The Mac's computer name, or the server's name.
    pub name: String,
    /// Its single-use pairing code (MOB-012).
    pub code: String,
    /// It's the Mac whose QR this is, not one of its servers.
    pub mac: bool,
}

/// What the phone is, for the machine's Devices (MOB-014, MOB-025).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DevicePlatform {
    Iphone,
    Ipad,
}

/// A redeemed code: the phone's token for that machine, and the hello it
/// answered first.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Redeemed {
    pub token: String,
    /// `nodus_wire::Hello` as JSON: its name, kind, version and features.
    pub hello: String,
}

/// Why a link couldn't be read, or a machine didn't pair.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum PairError {
    /// It isn't a pairing link, or it's from a newer Nodus (MOB-011).
    #[error("{message}")]
    Link { message: String },
    /// Nothing answered at the machine's address in time (MOB-015,
    /// MOB-017): it's off or asleep, or Tailscale isn't on.
    #[error("{message}")]
    Unreachable { message: String },
    /// It answered no, in its own words where it gave some: a code that's
    /// expired or used, too many tries, another version (MOB-022, MOB-023).
    #[error("{message}")]
    Refused { message: String },
}

/// The machines a pairing link names, the Mac first, then its servers in
/// the order the Mac added them.
#[uniffi::export]
pub fn read_pair_link(link: &str) -> Result<Vec<PairTarget>, PairError> {
    let link = PairLink::from_link(link).map_err(|message| PairError::Link {
        message: message.to_owned(),
    })?;
    let target = |machine: PairMachine, mac: bool| PairTarget {
        url: machine.url,
        name: machine.name,
        code: machine.code,
        mac,
    };
    Ok(link
        .mac
        .map(|mac| target(mac, true))
        .into_iter()
        .chain(link.servers.into_iter().map(|server| target(server, false)))
        .collect())
}

/// Redeems `code` with the machine at `url` (MOB-014): its hello first, to
/// see it's there and speaks this protocol, then `POST /api/pair/redeem`.
/// The code goes without a proof, as MOB-016 says.
#[uniffi::export]
pub async fn redeem(
    url: String,
    code: String,
    device_name: String,
    platform: DevicePlatform,
) -> Result<Redeemed, PairError> {
    let platform = match platform {
        DevicePlatform::Iphone => Platform::Iphone,
        DevicePlatform::Ipad => Platform::Ipad,
    };
    let redeeming = crate::runtime().spawn(async move {
        let hello = within(client::hello(&url)).await?;
        if hello.protocol != PROTOCOL {
            return Err(PairError::Refused {
                message: ANOTHER_VERSION.to_owned(),
            });
        }
        let redeemed = within(client::redeem(&url, &code, &device_name, platform)).await?;
        Ok(Redeemed {
            token: redeemed.token,
            hello: nodus_domain::json::to_string(&hello).unwrap_or_default(),
        })
    });
    redeeming.await.unwrap_or_else(|_| {
        Err(PairError::Unreachable {
            message: nodus_remote::DISCONNECTED.to_owned(),
        })
    })
}

/// A request that gets [`ANSWER_WITHIN`] to answer.
async fn within<T>(request: impl Future<Output = Result<T, ConnectError>>) -> Result<T, PairError> {
    match tokio::time::timeout(ANSWER_WITHIN, request).await {
        Ok(answer) => answer.map_err(PairError::from),
        Err(_) => Err(PairError::Unreachable {
            message: "It didn’t answer".to_owned(),
        }),
    }
}

impl From<ConnectError> for PairError {
    fn from(err: ConnectError) -> Self {
        match err {
            ConnectError::Io(_) => Self::Unreachable {
                message: err.to_string(),
            },
            ConnectError::Address(_) => Self::Link {
                message: nodus_wire::NOT_A_PAIR_LINK.to_owned(),
            },
            ConnectError::Answered { message, .. } => Self::Refused { message },
            ConnectError::Refused(_) | ConnectError::Protocol(_) | ConnectError::NotTheServer => Self::Refused {
                message: err.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_lists_the_mac_then_its_servers() {
        let machine = |url: &str, name: &str, code: &str| PairMachine {
            url: url.to_owned(),
            name: name.to_owned(),
            code: code.to_owned(),
        };
        let link = PairLink {
            v: nodus_wire::PAIR_LINK_VERSION,
            mac: Some(machine("http://100.64.0.2:7421", "Studio", "c-mac")),
            servers: vec![
                machine("http://100.64.0.9:7420", "Box", "c-box"),
                machine("http://100.64.0.7:7420", "Team", "c-team"),
            ],
        }
        .to_link();
        let read = read_pair_link(&link).unwrap();
        assert_eq!(
            read.iter()
                .map(|t| (t.name.as_str(), t.code.as_str(), t.mac))
                .collect::<Vec<_>>(),
            [
                ("Studio", "c-mac", true),
                ("Box", "c-box", false),
                ("Team", "c-team", false)
            ]
        );

        let servers_only = PairLink {
            v: nodus_wire::PAIR_LINK_VERSION,
            mac: None,
            servers: vec![machine("http://100.64.0.9:7420", "Box", "c-box")],
        }
        .to_link();
        assert!(!read_pair_link(&servers_only).unwrap()[0].mac);
    }

    #[test]
    fn a_link_that_isnt_one_says_so() {
        assert_eq!(
            read_pair_link("https://example.com"),
            Err(PairError::Link {
                message: nodus_wire::NOT_A_PAIR_LINK.to_owned()
            })
        );
    }
}
