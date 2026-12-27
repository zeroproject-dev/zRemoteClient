//! Opt-in interoperability with an independent RD Gateway. Both hosts, the
//! gateway and the identity are confined to a private loopback namespace.
use super::fixture;
use crate::{
    Preferences,
    access::{Method, Route},
    session::{self, Engine, Input, Notice, Profile},
};
use ironrdp_server::{Credentials, RdpServer};
use std::{sync::atomic::Ordering, time::Duration};
use tokio::{
    net::TcpListener,
    task::LocalSet,
    time::{sleep, timeout},
};
use zeroize::Zeroizing;

fn connect(port: u16) -> session::Link {
    let profile = Profile {
        server: format!("127.0.0.1:{port}"),
        username: "fixture".into(),
        engine: Engine::FreeRDP,
        nla: true,
        route: Route {
            method: Method::Gateway,
            via: "127.0.0.1:9443".into(),
            review: false,
        },
        ..Default::default()
    };
    let link = session::start_configured(
        profile,
        Some(Zeroizing::new("local-only-test".into())),
        (800, 600),
        None,
        &Preferences {
            disable_reconnect: true,
            ..Default::default()
        },
    );
    link.audio.use_test_sink();
    link
}

async fn exercise(gateway_pin: &str) {
    let allowed = TcpListener::bind("127.0.0.1:3390").await.unwrap();
    let denied = TcpListener::bind("127.0.0.1:3391").await.unwrap();
    let receiver = fixture::Receiver::default();
    let pointer = receiver.7.clone();
    let (tls, pin, key) = fixture::local_tls().unwrap();
    let expected = pin
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    assert_ne!(gateway_pin, expected);
    let display = fixture::display(&receiver, 1, true, false).unwrap();
    let mut srv = RdpServer::builder()
        .with_addr(allowed.local_addr().unwrap())
        .with_hybrid(tls, key)
        .with_input_handler(receiver)
        .with_display_handler(display)
        .build();
    srv.set_credentials(Some(Credentials {
        username: "fixture".into(),
        password: "local-only-test".into(),
        domain: None,
    }));
    let server = tokio::task::spawn_local(async move {
        let (socket, _) = allowed.accept().await.unwrap();
        drop(allowed);
        srv.run_connection(socket).await
    });
    let link = connect(3390);
    let mut verified = (false, false);
    let mut sent = false;
    loop {
        while let Ok(event) = link.notices.try_recv() {
            match event {
                Notice::Certificate(hash, reply, gateway) => {
                    if gateway {
                        assert_eq!(hash, gateway_pin);
                        verified.0 = true;
                    } else {
                        assert!(verified.0);
                        assert_eq!(hash, expected);
                        verified.1 = true;
                    }
                    reply.send(true).unwrap();
                }
                Notice::End(e) => panic!("Gateway session failed after {verified:?}: {e}"),
                Notice::Fallback => panic!("Unexpected fallback"),
            }
        }
        let (serial, size) = {
            let frame = link.frame.lock().unwrap();
            (frame.serial, frame.size)
        };
        if !sent && serial > 0 && size == [800, 600] {
            assert_eq!(verified, (true, true));
            link.send(Input::Mouse(0x0800, 137, 96));
            link.send(Input::Mouse(0xc000, 137, 96));
            link.send(Input::Mouse(0x4000, 137, 96));
            link.send(Input::Resize(1024, 768));
            sent = true;
        }
        if sent && size == [1024, 768] && pointer.load(Ordering::Acquire) == 3 {
            eprintln!(
                "RD Gateway: both TLS certificates, NLA, desktop, middle click and resize OK"
            );
            break;
        }
        sleep(Duration::from_millis(15)).await;
    }
    drop(link);
    let _ = timeout(Duration::from_secs(4), server).await;
    // The gateway explicitly disallows this listening port. A direct retry
    // would be visible even if no RDP handshake completed.
    let link = connect(3391);
    let mut verified = false;
    loop {
        tokio::select! {
            _ = denied.accept() => panic!("Destination reached despite gateway policy"),
            _ = sleep(Duration::from_millis(15)) => {}
        }
        while let Ok(event) = link.notices.try_recv() {
            match event {
                Notice::Certificate(hash, reply, gateway) => {
                    assert!(gateway);
                    assert_eq!(hash, gateway_pin);
                    verified = true;
                    reply.send(true).unwrap();
                }
                Notice::End(_) => {
                    assert!(verified);
                    assert_eq!(link.frame.lock().unwrap().serial, 0);
                    assert!(
                        timeout(Duration::from_millis(300), denied.accept())
                            .await
                            .is_err()
                    );
                    eprintln!("RD Gateway: policy denial without direct fallback OK");
                    return;
                }
                Notice::Fallback => panic!("Unexpected fallback"),
            }
        }
    }
}

#[test]
#[ignore = "requires the isolated rdpgw instance from scripts/gateway-lab.ps1"]
fn isolated_gateway() {
    let pin = std::env::var("ZRC_RDG_LAB_PIN").expect("Gateway certificate fingerprint");
    assert!(crate::native::available());
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(LocalSet::new().run_until(async {
        timeout(Duration::from_secs(45), exercise(pin.trim()))
            .await
            .expect("Gateway test stalled");
    }));
}
