//! The Mac's gate with Tailscale's answer stood in for: a phone from
//! another Tailscale user gets nothing, even with a good code or token
//! (MOB-034); and the listener comes and goes with the phones (MOB-032).

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nodus_core::{EnvSource, NodusConfig};
use nodus_wire::Platform;
use nodus_wire::client::{Client, ConnectError, redeem};

use super::*;
use crate::phones::tailnet::Checking;

/// Says the peer is the Mac's own user, until it's told otherwise.
struct Switch(Arc<AtomicBool>);

impl Peers for Switch {
    fn check(&self, _peer: IpAddr) -> Checking<'_> {
        let same = self.0.load(Ordering::Relaxed);
        Box::pin(async move {
            if same {
                Ok(None)
            } else {
                Err("not this Mac's Tailscale user".to_owned())
            }
        })
    }
}

#[tokio::test]
async fn only_the_macs_own_tailscale_user_gets_in() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("userData");
    let core = Nodus::start(NodusConfig {
        env: EnvSource::Given(nodus_platform::Env::from_process()),
        home: dir.path().join("home"),
        ..NodusConfig::new(&data, tokio::runtime::Handle::current())
    })
    .unwrap();
    let same = Arc::new(AtomicBool::new(false));
    let phones = Phones::start_with(
        core.clone(),
        &data,
        Some("127.0.0.1:0".parse().unwrap()),
        Box::new(Switch(Arc::clone(&same))),
    );
    let wait = Duration::from_secs(5);
    // Nothing listens with no phone and no QR.
    assert_eq!(phones.listening(Duration::from_millis(200)).await, None);

    let code = phones.show_code();
    let url = format!("http://{}", phones.listening(wait).await.unwrap());
    // Someone else's phone can't redeem the code, nor use up a try.
    let refused = redeem(&url, &code.code, "Their iPhone", Platform::Iphone).await;
    assert!(
        matches!(&refused, Err(ConnectError::Answered { status: 403, .. })),
        "{refused:?}"
    );
    same.store(true, Ordering::Relaxed);
    let token = redeem(&url, &code.code, "My iPhone", Platform::Iphone)
        .await
        .unwrap()
        .token;
    phones.hide_code();

    // A good token, from someone else's device, gets 403.
    same.store(false, Ordering::Relaxed);
    let refused = Client::connect(&url, &token).await.err();
    assert!(matches!(refused, Some(ConnectError::Refused(403))), "{refused:?}");
    same.store(true, Ordering::Relaxed);
    let (client, _events) = Client::connect(&url, &token).await.unwrap();
    assert_eq!(phones.phones().len(), 1);

    // Removing the phone closes its socket, and with no phone and no QR,
    // nothing listens.
    let id = phones.phones()[0].id.clone();
    assert!(phones.remove(&id));
    let closed = tokio::time::timeout(wait, client.closed()).await.unwrap();
    assert!(closed.reason.contains("removed"), "{closed:?}");
    let mut address = phones.address.clone();
    tokio::time::timeout(wait, address.wait_for(Option::is_none))
        .await
        .unwrap()
        .unwrap();
    assert!(Client::connect(&url, &token).await.is_err());

    drop(phones);
    core.shutdown();
}
