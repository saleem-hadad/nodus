//! The Mac answers its paired phones (27 MOB-028…MOB-041): the app's core
//! behind the Mac's gate, on loopback as a debug build may listen
//! (MOB-048), reached with nodus-wire's client as a phone reaches it.

use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Request as HttpRequest, Response};
use hyper_util::rt::TokioIo;
use nodus_core::{EnvSource, Nodus, NodusConfig};
use nodus_domain::{BoardSnapshot, Project, TranscribeResult};
use nodus_platform::Env;
use nodus_platform::env::EnvMap;
use nodus_server::phones::Phones;
use nodus_wire::client::{Client, ConnectError, hello, redeem};
use nodus_wire::{MachineKind, Platform, Request};
use serde_json::json;

const WAIT: Duration = Duration::from_secs(10);
/// The Mac's xAI key, from its shell (VOICE-002).
const KEY: &str = "xai-test-key";

/// A Mac's core, with one project of its own and one linked from a server.
struct Mac {
    _dir: tempfile::TempDir,
    data: std::path::PathBuf,
    core: Nodus,
}

impl Mac {
    fn start(voice_url: Option<String>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("userData");
        let shop = dir.path().join("shop");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&shop).unwrap();
        let state = json!({
            "projects": [
                { "id": "shop", "name": "Shop", "repoPath": shop, "color": "blue", "createdAt": 1 },
                { "id": "infra", "name": "Infra", "repoPath": "", "color": "green", "createdAt": 2, "server": "s1" }
            ],
            "servers": [{ "id": "s1", "url": "http://127.0.0.1:9", "name": "Studio" }]
        });
        std::fs::write(data.join("state.json"), state.to_string()).unwrap();
        let mut vars = EnvMap::new();
        vars.insert("PATH".into(), "/usr/bin:/bin".into());
        vars.insert("XAI_API_KEY".into(), KEY.into());
        let core = Nodus::start(NodusConfig {
            env: EnvSource::Given(Env::given(vars, Some(&dir.path().join("home")))),
            home: dir.path().join("home"),
            voice_url,
            ..NodusConfig::new(&data, tokio::runtime::Handle::current())
        })
        .unwrap();
        Self { _dir: dir, data, core }
    }

    fn phones(&self) -> Phones {
        let phones = Phones::start(self.core.clone(), &self.data, Some("127.0.0.1:0".parse().unwrap())).unwrap();
        // MOB-032: it listens only once a phone is paired or the QR is up.
        assert_eq!(phones.address(), None);
        phones
    }
}

/// Pairs a phone through the Mac's QR, as a phone redeems its code, and
/// gives the address and the phone's token.
async fn pair(phones: &Phones, name: &str) -> (String, String) {
    let code = phones.show_code();
    let url = format!("http://{}", phones.listening(WAIT).await.expect("listening"));
    let token = redeem(&url, &code.code, name, Platform::Iphone).await.unwrap().token;
    phones.hide_code();
    (url, token)
}

/// xAI's speech to text, stood in for: it answers every recording with
/// the same words, and keeps the key and the size of what it was sent.
async fn transcriber() -> (String, Arc<Mutex<Vec<(String, usize)>>>) {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/stt", listener.local_addr().unwrap());
    let kept = Arc::clone(&heard);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let kept = Arc::clone(&kept);
            let service = hyper::service::service_fn(move |req: HttpRequest<hyper::body::Incoming>| {
                let kept = Arc::clone(&kept);
                async move {
                    let key = req.headers()["authorization"].to_str().unwrap_or("").to_owned();
                    let body = req.into_body().collect().await.map_or(0, |b| b.to_bytes().len());
                    kept.lock().unwrap().push((key, body));
                    let answer = Full::new(Bytes::from(r#"{"text":"Ship the search page"}"#));
                    Ok::<_, Infallible>(Response::new(answer))
                }
            });
            tokio::spawn(hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service));
        }
    });
    (url, heard)
}

/// MOB-030, MOB-037…MOB-041: a paired phone loads the Mac's own boards,
/// and is turned away from what only a server answers and from the
/// projects the Mac links from a server.
#[tokio::test(flavor = "multi_thread")]
async fn a_paired_phone_gets_the_macs_own_projects_only() {
    let (voice_url, heard) = transcriber().await;
    let mac = Mac::start(Some(voice_url));
    let phones = mac.phones();
    let (url, token) = pair(&phones, "Saleem’s iPhone").await;

    // MOB-041.
    let said = hello(&url).await.unwrap();
    assert_eq!(
        (said.kind, said.needs_setup, said.calls),
        (MachineKind::Mac, false, false)
    );

    let (client, _events) = Client::connect(&url, &token).await.unwrap();
    let projects: Vec<Project> = client.call_as(&Request::ProjectsList {}).await.unwrap();
    let ids: Vec<&str> = projects.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["shop"], "a server project isn't the Mac's to list");
    let stats = client.call(&Request::ProjectsStats {}).await.unwrap();
    assert!(stats.get("shop").is_some() && stats.get("infra").is_none(), "{stats}");

    // A local project's board.
    let board: BoardSnapshot = client
        .call_as(&Request::BoardLoad {
            project_id: "shop".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        (board.project.id.as_str(), board.project.name.as_str()),
        ("shop", "Shop")
    );
    client
        .call(&Request::Watch {
            projects: vec!["shop".into()],
        })
        .await
        .unwrap();

    // MOB-039: what only a server answers.
    for (call, args) in [
        ("accounts:list", json!({})),
        ("members:list", json!({})),
        ("setup:status", json!({})),
        ("github:repos", json!({})),
        ("server:info", json!({})),
        ("devices:list", json!({})),
        ("updates:check", json!({})),
    ] {
        let err = client.call_named(call, args).await.unwrap_err();
        assert_eq!(err.message, "Not available on a Mac", "{call}");
    }

    // MOB-040: the project the Mac links from a server, however it's named.
    let infra = "Infra is on Studio. Your phone reaches it there.";
    for request in [
        Request::BoardLoad {
            project_id: "infra".into(),
        },
        Request::Watch {
            projects: vec!["shop".into(), "infra".into()],
        },
        Request::ProjectsRemove { id: "infra".into() },
        Request::SessionOpen {
            project_id: "infra".into(),
            session_id: "s-1".into(),
            cols: Some(80.0),
            rows: Some(24.0),
        },
    ] {
        let err = client.call(&request).await.unwrap_err();
        assert_eq!(err.message, infra, "{}", request.name());
    }
    assert!(mac.core.projects().list().await.iter().any(|p| p.id == "infra"));

    // MOB-038: the Mac transcribes with its own key, whichever machine the
    // words are for.
    let audio = vec![7u8; 600];
    let words = client
        .call_named(
            "voice:transcribe",
            json!({ "audio": base64_of(&audio), "mimeType": "audio/mp4", "projectId": "infra" }),
        )
        .await
        .unwrap();
    let words: TranscribeResult = serde_json::from_value(words).unwrap();
    assert_eq!(
        words,
        TranscribeResult::Text {
            text: "Ship the search page".into()
        }
    );
    let heard = heard.lock().unwrap().clone();
    assert_eq!(heard.len(), 1);
    assert_eq!(heard[0].0, format!("Bearer {KEY}"));
    assert!(heard[0].1 > audio.len(), "the recording went with it: {heard:?}");
    let bad = client
        .call_named(
            "voice:transcribe",
            json!({ "audio": "not base64!", "mimeType": "audio/mp4" }),
        )
        .await
        .unwrap_err();
    assert!(bad.message.starts_with("Bad arguments"), "{bad:?}");

    client.close();
    drop(phones);
    mac.core.shutdown();
}

/// MOB-028, MOB-033: the Mac's code is redeemed once for a token that
/// opens the socket; a used code, a wrong one and no code at all get
/// nothing, and the Mac makes no codes for anyone else.
#[tokio::test(flavor = "multi_thread")]
async fn a_mac_code_pairs_a_phone_once() {
    let mac = Mac::start(None);
    let phones = mac.phones();
    let code = phones.show_code();
    let url = format!("http://{}", phones.listening(WAIT).await.unwrap());

    let token = redeem(&url, &code.code, "Saleem’s iPad", Platform::Ipad)
        .await
        .unwrap()
        .token;
    let again = redeem(&url, &code.code, "Another", Platform::Iphone).await;
    assert!(
        matches!(&again, Err(ConnectError::Answered { status: 401, message }) if message.contains("expired or was used")),
        "{again:?}"
    );
    let unknown = redeem(&url, "not-a-code", "Another", Platform::Iphone).await;
    assert!(matches!(unknown, Err(ConnectError::Answered { status: 401, .. })));

    // The phone is kept by its token's hash, never the token.
    let paired = phones.phones();
    assert_eq!(paired.len(), 1);
    assert_eq!(
        (paired[0].name.as_str(), paired[0].platform),
        ("Saleem’s iPad", Platform::Ipad)
    );
    let kept = std::fs::read_to_string(mac.data.join("phones.json")).unwrap();
    assert!(!kept.contains(&token) && !kept.contains(&code.code), "{kept}");

    // The token opens the socket; nothing else does.
    let (client, _events) = Client::connect(&url, &token).await.unwrap();
    let projects: Vec<Project> = client.call_as(&Request::ProjectsList {}).await.unwrap();
    assert_eq!(projects.len(), 1);
    assert!(matches!(
        Client::connect(&url, "a-token-it-never-gave").await.err(),
        Some(ConnectError::Refused(401))
    ));
    // No `POST /api/pair/code` on a Mac: Settings → Phones makes its codes.
    let made = nodus_wire::client::pair_code(&url, &token).await;
    assert!(
        matches!(made, Err(ConnectError::Answered { status: 404, .. })),
        "{made:?}"
    );

    // Still listening with the QR down, for the paired phone (MOB-032).
    phones.hide_code();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(phones.address().is_some());
    assert!(phones.phones()[0].connected);

    client.close();
    drop(phones);
    mac.core.shutdown();
}

/// MOB-023: 10 tries an hour, right or wrong.
#[tokio::test(flavor = "multi_thread")]
async fn a_mac_takes_ten_tries_an_hour() {
    let mac = Mac::start(None);
    let phones = mac.phones();
    let code = phones.show_code();
    let url = format!("http://{}", phones.listening(WAIT).await.unwrap());
    for _ in 0..10 {
        assert!(redeem(&url, "wrong", "Guess", Platform::Iphone).await.is_err());
    }
    let too_many = redeem(&url, &code.code, "Mine", Platform::Iphone).await;
    assert!(
        matches!(&too_many, Err(ConnectError::Answered { status: 429, .. })),
        "{too_many:?}"
    );
    assert!(phones.phones().is_empty());
    drop(phones);
    mac.core.shutdown();
}

fn base64_of(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
