//! Setting a server up, signing in, members and devices (SRV-040…045,
//! SRV-060…063, SRV-210): the HTTP routes outside the WebSocket and what
//! they take and give, and the types the server's own calls answer with.
//!
//! Every body is JSON. A route that fails answers its HTTP status with
//! [`HttpError`], `{ "message": "…" }`, in words the app can show as they are.
//!
//! ```text
//! POST /api/setup/claim           { code }                 → { token }        (SRV-060)
//! POST /api/github/setup/nonce    Bearer setup or device   → { nonce, expiresAt }
//!                                 { workflows? }
//! GET  /github/setup/start?nonce=…&owner=<org or empty>    → a page that posts the manifest to GitHub
//! GET  /github/setup/callback?code=…&state=<nonce>         → a page: the App is made, or why not
//! POST /api/auth/device           { deviceName }           → { userCode, verificationUri, handle, interval, expiresIn }
//!                                 (Bearer setup token while there are no members)
//! POST /api/auth/device/poll      { handle }               → SignInPoll
//! POST /api/pair/code             Bearer member's device   → { code, expiresAt }   (27 MOB-021)
//! POST /api/pair/redeem           { code, deviceName,      → { token }             (27 MOB-022)
//!                                   platform }
//! ```
//!
//! The pairing QR holds a [`PairLink`] (27 MOB-011).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `POST`: [`SetupClaim`] → [`SetupClaimed`].
pub const SETUP_CLAIM_PATH: &str = "/api/setup/claim";
/// `POST`, with a setup or device token: [`NonceRequest`] → [`Nonce`].
pub const GITHUB_NONCE_PATH: &str = "/api/github/setup/nonce";
/// `GET ?nonce=…&owner=…`, opened in the browser.
pub const GITHUB_START_PATH: &str = "/github/setup/start";
/// `GET ?code=…&state=…`, where GitHub sends the browser back.
pub const GITHUB_CALLBACK_PATH: &str = "/github/setup/callback";
/// `POST`: [`SignInStart`] → [`SignInStarted`].
pub const SIGN_IN_PATH: &str = "/api/auth/device";
/// `POST`: [`SignInPollRequest`] → [`SignInPoll`].
pub const SIGN_IN_POLL_PATH: &str = "/api/auth/device/poll";

/// `POST`, with a member's device token: [`PairCode`] (27 MOB-021).
pub const PAIR_CODE_PATH: &str = "/api/pair/code";
/// `POST`: [`PairRedeem`] → [`PairRedeemed`] (27 MOB-022).
pub const PAIR_REDEEM_PATH: &str = "/api/pair/redeem";

/// What a route that failed answers, with its HTTP status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpError {
    pub message: String,
}

// ---- setup (SRV-060, SRV-061)

/// The code `nodus setup-code` printed, as typed: `K7QM-4RXD`, any case,
/// with or without the dash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupClaim {
    pub code: String,
}

/// A setup token: for wizard steps 1 and 2 only, until an hour passes
/// without it being used, or until the first member signs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupClaimed {
    pub token: String,
}

/// The wizard's steps, in order (SRV-061).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetupStep {
    /// 1. The server's name.
    Name,
    /// 2. The GitHub App, installing it, and the first sign-in.
    Github,
    /// 3. Inviting members; can be skipped.
    Members,
    /// 4. Claude accounts (slice 5).
    Accounts,
    /// 5. The first project (slice 4).
    Project,
    /// Every step is done.
    Done,
}

impl SetupStep {
    /// The steps a wizard goes through, in order.
    pub const ALL: [Self; 5] = [Self::Name, Self::Github, Self::Members, Self::Accounts, Self::Project];
}

/// `setup:status`: where the wizard stands, so closing the app resumes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    /// Until step 2 makes the first member.
    pub needs_setup: bool,
    /// The first step not done yet.
    pub step: SetupStep,
    /// The steps done, in order.
    pub done: Vec<SetupStep>,
    /// The server's name: the machine's until step 1 names it.
    pub name: String,
    /// The App, once step 2 has made it.
    pub github: Option<GithubApp>,
}

// ---- the GitHub App (SRV-062, SRV-063)

/// What the app asks with a nonce.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NonceRequest {
    /// "Let sessions change GitHub Actions workflows": asks for `workflows:
    /// write`. Off unless asked (SRV-062).
    #[serde(default)]
    pub workflows: bool,
}

/// A single-use nonce for [`GITHUB_START_PATH`], and GitHub's `state`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Nonce {
    pub nonce: String,
    /// Milliseconds since the epoch: 10 minutes from when it was given.
    pub expires_at: f64,
}

/// The server's GitHub App, without anything secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubApp {
    pub app_id: u64,
    pub slug: String,
    pub name: String,
    /// The account or organization that owns it.
    pub owner: Option<String>,
    /// Its page on GitHub.
    pub html_url: String,
    /// Public: the device flow names it.
    pub client_id: String,
    /// Whether it was given `workflows: write`.
    pub workflows: bool,
}

/// One installation of the App.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installation {
    pub id: u64,
    /// The account or organization it's installed on.
    pub account: String,
    /// `User` or `Organization`.
    pub account_type: String,
    /// `all` or `selected`.
    pub repository_selection: String,
    pub html_url: String,
}

/// A repository one of the App's installations reaches, which a server
/// project can be added from (SRV-120).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubRepo {
    /// `owner/name`.
    pub full_name: String,
    pub private: bool,
    pub default_branch: String,
    pub installation_id: u64,
}

// ---- signing in (SRV-041)

/// Starts a sign-in. While the server has no members, only a request with
/// the setup token can make the first one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInStart {
    /// The computer's name, shown in Devices.
    pub device_name: String,
}

/// The code to show, and the handle to poll with: random, never the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInStarted {
    pub user_code: String,
    /// `https://github.com/login/device`.
    pub verification_uri: String,
    pub handle: String,
    /// Seconds to wait between polls.
    pub interval: u64,
    /// Seconds until the code expires.
    pub expires_in: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInPollRequest {
    pub handle: String,
}

/// Where a sign-in stands. `pending` and `signed-in` are HTTP 200,
/// `refused` and `denied` 403, `expired` 410.
// One answer to one poll: its size doesn't matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum SignInPoll {
    /// Not yet: poll again after `interval` seconds.
    Pending { interval: u64 },
    /// The device's token: `Authorization: Bearer` from now on. Shown once.
    SignedIn {
        token: String,
        member: Member,
        device: Device,
    },
    /// `<login> isn't a member of this server. Ask a member to invite you.`
    Refused { message: String },
    /// The person said no on GitHub.
    Denied { message: String },
    /// The code expired, or the handle isn't one the server gave.
    Expired { message: String },
}

// ---- pairing a phone (27 MOB-021…MOB-025)

/// A code a phone redeems for a device token of its own: single-use, dead
/// 10 minutes after it was made, and bound to the member whose device
/// asked for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairCode {
    /// 32 random bytes as base64url, unpadded.
    pub code: String,
    /// Milliseconds since the epoch.
    pub expires_at: f64,
}

/// What a phone redeems a code with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRedeem {
    pub code: String,
    /// The phone's name, shown in Devices.
    pub device_name: String,
    pub platform: Platform,
}

/// The phone's device token: `Authorization: Bearer` from now on. Shown once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRedeemed {
    pub token: String,
}

/// What a paired device is (27 MOB-025). An app that signed in with
/// GitHub has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Iphone,
    Ipad,
}

/// How a pairing link starts: the `nodus` scheme, then the payload in the
/// fragment, which never goes in a request (27 MOB-011).
pub const PAIR_LINK_START: &str = "nodus://pair#";

/// The pairing link's version, `v`.
pub const PAIR_LINK_VERSION: u32 = 1;

/// What a link with a `v` this Nodus doesn't know says (MOB-011).
pub const PAIR_LINK_NEWER: &str = "This code is from a newer Nodus. Update the app.";

/// What a link that isn't a pairing link, or can't be read, says.
pub const NOT_A_PAIR_LINK: &str = "That isn’t a Nodus pairing code.";

/// What the pairing QR holds (27 MOB-011): `nodus://pair#<payload>`, the
/// payload this as JSON in base64url, unpadded. Each machine in it takes
/// its own code once (MOB-014).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairLink {
    pub v: u32,
    /// The Mac; null when it can't listen (MOB-057).
    pub mac: Option<PairMachine>,
    /// The servers that gave a code, in the order the Mac added them.
    pub servers: Vec<PairMachine>,
}

/// A machine in a pairing link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairMachine {
    /// `http://<address>:<port>`.
    pub url: String,
    /// The Mac's computer name, or the server's name from its hello.
    pub name: String,
    /// Its pairing code (MOB-012).
    pub code: String,
}

impl PairLink {
    /// The link, as the QR holds it.
    pub fn to_link(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_default();
        format!("{PAIR_LINK_START}{}", URL_SAFE_NO_PAD.encode(json))
    }

    /// A link read back, by the phone ([`NOT_A_PAIR_LINK`], or
    /// [`PAIR_LINK_NEWER`] for a `v` it doesn't know).
    pub fn from_link(link: &str) -> Result<Self, &'static str> {
        let payload = link.trim().strip_prefix(PAIR_LINK_START).ok_or(NOT_A_PAIR_LINK)?;
        let json = URL_SAFE_NO_PAD.decode(payload).map_err(|_| NOT_A_PAIR_LINK)?;
        let read: Value = serde_json::from_slice(&json).map_err(|_| NOT_A_PAIR_LINK)?;
        match read["v"].as_u64() {
            Some(v) if v == u64::from(PAIR_LINK_VERSION) => {}
            Some(v) if v > u64::from(PAIR_LINK_VERSION) => return Err(PAIR_LINK_NEWER),
            _ => return Err(NOT_A_PAIR_LINK),
        }
        serde_json::from_value(read).map_err(|_| NOT_A_PAIR_LINK)
    }
}

// ---- people (SRV-040, SRV-042)

/// A member, matched by `githubId`; `login` is for showing, refreshed at
/// each sign-in (SRV-040).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub github_id: u64,
    pub login: String,
    pub name: Option<String>,
    /// Only on `avatars.githubusercontent.com` (SRV-045).
    pub avatar_url: Option<String>,
    /// Who invited them; none for the first member.
    pub added_by: Option<String>,
    pub added_at: f64,
}

/// A device's Tailscale identity, from `tailscale whois` when it signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleIdentity {
    /// The tailnet user, `someone@example.com`.
    pub user: Option<String>,
    /// The machine's name on the tailnet.
    pub node: Option<String>,
}

/// A signed-in device (SRV-042). Its token is never shown again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub github_id: u64,
    /// Its member's login.
    pub login: String,
    pub tailscale: Option<TailscaleIdentity>,
    /// A paired phone's platform (27 MOB-025); none for an app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<Platform>,
    pub created_at: f64,
    pub last_seen_at: f64,
    /// Whether it's the device asking.
    #[serde(default)]
    pub current: bool,
}

/// One line of `audit.jsonl` (SRV-210).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditLine {
    /// Milliseconds since the epoch.
    pub time: f64,
    /// `member.signed-in`, `device.revoked`, `github.key-replaced`, …
    pub event: String,
    /// Who did it, when a member did.
    pub member: Option<AuditMember>,
    /// From which device.
    pub device: Option<AuditDevice>,
    #[serde(default)]
    pub details: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditMember {
    pub github_id: u64,
    pub login: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditDevice {
    pub id: String,
    pub name: String,
}

// ---- the server

/// `server:info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    pub needs_setup: bool,
    pub github: Option<GithubApp>,
    /// The App's installations, as GitHub says now.
    pub installations: Vec<Installation>,
    /// Why they couldn't be asked, when they couldn't.
    pub installations_error: Option<String>,
    pub tailscale: TailscaleStatus,
}

/// This machine on the tailnet (SRV-029).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleStatus {
    /// Whether `tailscale status` answered.
    pub running: bool,
    /// Whether the machine carries `tag:nodus`. Settings warn when not.
    pub tagged: bool,
    /// Its tags.
    pub tags: Vec<String>,
}

/// The tag a server's machine carries on the tailnet (SRV-029).
pub const TAILSCALE_TAG: &str = "tag:nodus";

/// `{ "ev": "server-notice", "p": { "kind", "message" } }`: something every
/// connected member is told, such as a new device signing in (SRV-042).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    /// `device-signed-in`.
    pub kind: String,
    /// `Saleem signed in on Studio`.
    pub message: String,
}

/// The event name a [`Notice`] goes by.
pub const NOTICE_EVENT: &str = "server-notice";

/// A notice's kind: a device signed in for the first time.
pub const DEVICE_SIGNED_IN: &str = "device-signed-in";

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// 27 MOB-011: the QR's link is the scheme, then base64url JSON with no
    /// padding, `mac` null when the Mac can't listen; a phone reads it back,
    /// and says so for a newer `v` or a link that isn't one.
    #[test]
    fn a_pairing_link_is_base64url_json_in_the_fragment() {
        let machine = |url: &str, name: &str, code: &str| PairMachine {
            url: url.into(),
            name: name.into(),
            code: code.into(),
        };
        let link = PairLink {
            v: PAIR_LINK_VERSION,
            mac: Some(machine(
                "http://100.101.102.103:7421",
                "Saleem’s MacBook Pro",
                "mac-code",
            )),
            servers: vec![machine("http://box:7420", "Box", "box-code")],
        };
        let text = link.to_link();
        let payload = text.strip_prefix("nodus://pair#").unwrap();
        assert!(
            payload
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "{payload}"
        );
        let json: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap();
        assert_eq!(
            json,
            json!({
                "v": 1,
                "mac": { "url": "http://100.101.102.103:7421", "name": "Saleem’s MacBook Pro", "code": "mac-code" },
                "servers": [{ "url": "http://box:7420", "name": "Box", "code": "box-code" }],
            })
        );
        assert_eq!(PairLink::from_link(&text), Ok(link));

        let servers_only = PairLink {
            v: PAIR_LINK_VERSION,
            mac: None,
            servers: Vec::new(),
        };
        assert!(
            servers_only
                .to_link()
                .ends_with(&URL_SAFE_NO_PAD.encode(r#"{"v":1,"mac":null,"servers":[]}"#))
        );
        assert_eq!(PairLink::from_link(&servers_only.to_link()), Ok(servers_only));

        let newer = format!(
            "nodus://pair#{}",
            URL_SAFE_NO_PAD.encode(r#"{"v":2,"mac":null,"servers":[]}"#)
        );
        assert_eq!(PairLink::from_link(&newer), Err(PAIR_LINK_NEWER));
        for wrong in ["https://example.com", "nodus://pair#***", "nodus://pair#e30"] {
            assert_eq!(PairLink::from_link(wrong), Err(NOT_A_PAIR_LINK), "{wrong}");
        }
    }

    /// 27 MOB-022, MOB-025: what a phone redeems a code with, and a device
    /// with its platform; an app's device has none, and says none.
    #[test]
    fn a_phone_redeems_with_its_platform() {
        let redeem = PairRedeem {
            code: "abc".into(),
            device_name: "iPhone".into(),
            platform: Platform::Iphone,
        };
        assert_eq!(
            serde_json::to_value(&redeem).unwrap(),
            json!({ "code": "abc", "deviceName": "iPhone", "platform": "iphone" })
        );
        let ipad: PairRedeem =
            serde_json::from_value(json!({ "code": "c", "deviceName": "iPad", "platform": "ipad" })).unwrap();
        assert_eq!(ipad.platform, Platform::Ipad);
        let mac = json!({ "code": "c", "deviceName": "d", "platform": "mac" });
        assert!(serde_json::from_value::<PairRedeem>(mac).is_err());
        let made: PairCode = serde_json::from_value(json!({ "code": "c", "expiresAt": 1.0 })).unwrap();
        assert_eq!(made.expires_at, 1.0);

        let app = json!({
            "id": "d1", "name": "Studio", "githubId": 1, "login": "octo", "tailscale": null,
            "createdAt": 1.0, "lastSeenAt": 2.0, "current": true,
        });
        let device: Device = serde_json::from_value(app.clone()).unwrap();
        assert_eq!(device.platform, None);
        assert_eq!(serde_json::to_value(&device).unwrap(), app);
        let mut phone = app;
        phone["platform"] = json!("ipad");
        let device: Device = serde_json::from_value(phone).unwrap();
        assert_eq!(device.platform, Some(Platform::Ipad));
    }
}
