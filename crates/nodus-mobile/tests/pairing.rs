//! Pairing against the fake machine (27 MOB-011…MOB-022): its link read
//! back, its code redeemed once into a token that connects, and the reasons
//! a machine doesn't pair. The fake machine's spares and stopping, which the
//! app's away tests use, are checked here too.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nodus_mobile::{
    ConnectionState, DevicePlatform, Machine, MachineListener, MachineStatus, PairError, read_pair_link, redeem,
};
use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

#[path = "../examples/fake-machine/machine.rs"]
#[allow(dead_code, reason = "pairing needs no states or live times")]
mod fake;

use fake::{FakeMachine, Fixtures, TOKEN};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/ios/Fixtures")
}

async fn fake_machine(record: Option<&Path>) -> FakeMachine {
    let loaded = Fixtures::load(&fixtures(), TOKEN, record).unwrap();
    FakeMachine::start("127.0.0.1:0", loaded).await.unwrap()
}

/// One request to the fake machine's own routes: the status and the body.
async fn request(url: &str, method: &str, path: &str) -> (u16, String) {
    let authority = url.trim_start_matches("http://");
    let mut stream = TcpStream::connect(authority).await.unwrap();
    let head = format!("{method} {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Length: 0\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut answer = String::new();
    // The fake machine closes after each of these routes.
    stream.read_to_string(&mut answer).await.unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), body.to_owned())
}

struct Statuses(mpsc::UnboundedSender<MachineStatus>);

impl MachineListener for Statuses {
    fn status(&self, status: MachineStatus) {
        let _ = self.0.send(status);
    }
    fn event(&self, _: String) {}
    fn notice(&self, _: String) {}
}

async fn until(hearing: &mut mpsc::UnboundedReceiver<MachineStatus>, state: ConnectionState) -> MachineStatus {
    let wait = async {
        loop {
            match hearing.recv().await {
                Some(status) if status.state == state => return status,
                Some(_) => {}
                None => panic!("the listener went before {state:?}"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .unwrap_or_else(|_| panic!("no {state:?} status"))
}

/// MOB-011, MOB-014, MOB-022: the fake machine's link names it as the Mac
/// its hello says it is; its code redeems once, for a token it takes on
/// the socket from then on; a second redeem gets a server's words.
#[tokio::test]
async fn a_link_from_the_fake_machine_pairs_once() {
    let record = std::env::temp_dir().join(format!("nodus-mobile-pairing-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&record);
    let fake = fake_machine(Some(&record)).await;
    let (status, link) = request(&fake.url(), "GET", "/fake/pair-link").await;
    assert_eq!(status, 200);
    assert!(link.starts_with("nodus://pair#"), "{link}");

    let targets = read_pair_link(&link).unwrap();
    assert_eq!(targets.len(), 1);
    let studio = &targets[0];
    assert_eq!(
        (studio.url.as_str(), studio.name.as_str(), studio.mac),
        (fake.url().as_str(), "Studio", true)
    );

    let redeemed = redeem(
        studio.url.clone(),
        studio.code.clone(),
        "Test iPhone".into(),
        DevicePlatform::Iphone,
    )
    .await
    .unwrap();
    let hello: Value = serde_json::from_str(&redeemed.hello).unwrap();
    assert_eq!(
        (hello["name"].as_str(), hello["kind"].as_str()),
        (Some("Studio"), Some("mac"))
    );
    assert_ne!(redeemed.token, TOKEN);

    let (heard, mut hearing) = mpsc::unbounded_channel();
    let machine = Machine::connect(&studio.url, &redeemed.token, Arc::new(Statuses(heard)));
    until(&mut hearing, ConnectionState::Connected).await;
    let projects = machine.call("projects:list".into(), String::new()).await.unwrap();
    assert!(projects.contains("p-shop"), "{projects}");
    machine.close();

    let again = redeem(
        studio.url.clone(),
        studio.code.clone(),
        "Test iPhone".into(),
        DevicePlatform::Iphone,
    )
    .await;
    assert_eq!(
        again,
        Err(PairError::Refused {
            message: "That code has expired or was used. Show a new one on your Mac.".into()
        })
    );

    // A link can name it as a server, and each link has a code of its own.
    let (_, as_server) = request(&fake.url(), "GET", "/fake/pair-link?as=server").await;
    let server = &read_pair_link(&as_server).unwrap()[0];
    assert!(!server.mac);
    assert_ne!(server.code, studio.code);

    let recorded = std::fs::read_to_string(&record).unwrap();
    assert!(
        recorded.contains(r#""call":"pair:redeem""#) && recorded.contains(r#""deviceName":"Test iPhone""#),
        "{recorded}"
    );
    assert!(recorded.contains(r#""platform":"iphone""#), "{recorded}");
    assert!(!recorded.contains(&studio.code), "a code was recorded: {recorded}");
    let _ = std::fs::remove_file(&record);
}

/// MOB-015, MOB-017: nothing at the address is a machine that can't be
/// reached, which the app tells apart from one that said no.
#[tokio::test]
async fn nothing_at_the_address_cant_be_reached() {
    let fake = fake_machine(None).await;
    let url = fake.url();
    fake.stop();
    // Let the listener go.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let gone = redeem(url, "c".into(), "Test iPad".into(), DevicePlatform::Ipad).await;
    assert!(matches!(gone, Err(PairError::Unreachable { .. })), "{gone:?}");
}

/// The app's away tests: a spare fake machine, paired and connected, goes
/// offline when it's stopped, and its parent carries on.
#[tokio::test]
async fn a_spare_machine_stops_as_a_mac_goes_to_sleep() {
    let fake = fake_machine(None).await;
    let (status, body) = request(&fake.url(), "POST", "/fake/spare").await;
    assert_eq!(status, 200, "{body}");
    let spare: Value = serde_json::from_str(&body).unwrap();
    let spare = spare["url"].as_str().unwrap().to_owned();
    assert_ne!(spare, fake.url());

    let (_, link) = request(&spare, "GET", "/fake/pair-link").await;
    let target = &read_pair_link(&link).unwrap()[0];
    assert_eq!(target.url, spare);
    let redeemed = redeem(
        target.url.clone(),
        target.code.clone(),
        "Test iPhone".into(),
        DevicePlatform::Iphone,
    )
    .await
    .unwrap();
    let (heard, mut hearing) = mpsc::unbounded_channel();
    let machine = Machine::connect(&spare, &redeemed.token, Arc::new(Statuses(heard)));
    until(&mut hearing, ConnectionState::Connected).await;

    assert_eq!(request(&spare, "POST", "/fake/stop").await.0, 200);
    let status = until(&mut hearing, ConnectionState::Offline).await;
    assert!(status.error.is_some());
    machine.close();

    // The spare's token is its own; the parent still answers.
    let (_, link) = request(&fake.url(), "GET", "/fake/pair-link").await;
    assert_eq!(read_pair_link(&link).unwrap()[0].url, fake.url());
}
