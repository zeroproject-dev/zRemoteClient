//! Local, ephemeral, password-authenticated xrdp reference fixture.
use super::*;
use std::time::Instant;
#[ignore]
#[test]
fn local_xrdp() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let port = std::env::var("ZRC_XRDP_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let pin = std::env::var("ZRC_XRDP_PIN").unwrap();
    let hash = std::array::from_fn(|i| u8::from_str_radix(&pin[2 * i..2 * i + 2], 16).unwrap());
    let password = Zeroizing::new(std::env::var("ZRC_EPHEMERAL").unwrap());
    let p = Profile {
        server: format!("127.0.0.1:{port}"),
        engine: Engine::IronRDP,
        username: "qa".into(),
        ..Profile::default()
    };
    let link = session::start(p, password, (1280, 720), Some(hash));
    let start = Instant::now();
    for (step, target) in [[1280u16, 720], [3440, 1440], [1280, 720]]
        .into_iter()
        .enumerate()
    {
        if step != 0 {
            link.send(Input::Resize(target[0], target[1]));
        }
        loop {
            if let Ok(n) = link.notices.try_recv() {
                match n {
                    Notice::End(e) => panic!("{e}"),
                    Notice::Fallback => panic!("fallback"),
                    _ => {}
                }
            }
            if link.frame.lock().unwrap().size == target.map(u32::from) {
                println!("frame {target:?}");
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(18), "timeout");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(2000));
        assert!(
            !link
                .notices
                .try_iter()
                .any(|n| matches!(n, Notice::End(_) | Notice::Fallback))
        );
    }
}
