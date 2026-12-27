//! Explicit transport selection. Keep the destination name for TLS and NLA.
use crate::{Engine, Profile, tr};
use serde::{Deserialize, Serialize};
use std::{
    io,
    net::{IpAddr, Shutdown, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    thread,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    #[default]
    Direct,
    Ssh,
    Gateway,
}
impl std::fmt::Display for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Direct => tr("Directa"),
            Self::Ssh => tr("Túnel SSH"),
            Self::Gateway => "RD Gateway",
        })
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Route {
    pub method: Method,
    pub via: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub review: bool,
}

pub const INVALID: &str = "Usa un alias SSH local o un nombre de equipo válido.";
pub const SSH_FAILED: &str =
    "Falló el túnel SSH. Comprueba el alias, la clave de host, el agente y el permiso de reenvío.";
pub const GATEWAY_FAILED: &str =
    "No se pudo conectar mediante RD Gateway. Comprueba la dirección, el acceso y la cuenta.";
pub const REVIEW: &str = "Revisa la ruta importada y guarda el perfil antes de conectar.";

fn hostname(s: &str) -> bool {
    s.parse::<IpAddr>().is_ok()
        || (s.len() <= 255
            && s.starts_with(|c: char| c.is_ascii_alphanumeric())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
}
impl Route {
    pub fn direct(&self) -> bool {
        self.method == Method::Direct
    }
    pub fn gateway(&self) -> Option<(String, u16)> {
        if self.method != Method::Gateway {
            return None;
        }
        let via = &self.via;
        if let Ok(addr) = via.parse::<std::net::SocketAddr>() {
            return (addr.port() > 0).then(|| (addr.ip().to_string(), addr.port()));
        }
        let (host, port) = if via.parse::<IpAddr>().is_ok() {
            (via.as_str(), 443)
        } else if let Some((host, port)) = via.split_once(':') {
            (host, port.parse().ok()?)
        } else {
            (via.as_str(), 443)
        };
        (hostname(host) && port > 0).then(|| (host.to_ascii_lowercase(), port))
    }
    pub fn validate(&self, p: &Profile) -> Result<(), &'static str> {
        if self.direct() {
            return Ok(());
        }
        if self.review {
            return Err(REVIEW);
        }
        if !p.address().is_ok_and(|(host, _)| hostname(&host)) {
            return Err(INVALID);
        }
        if self.method == Method::Ssh {
            if !hostname(&self.via) {
                return Err(INVALID);
            }
        } else {
            if self.gateway().is_none() {
                return Err("Indica el servidor RD Gateway y un puerto válido.");
            }
            if p.engine != Engine::FreeRDP || !p.nla || p.username.trim().is_empty() {
                return Err("RD Gateway requiere FreeRDP, NLA y un usuario.");
            }
        }
        Ok(())
    }
}

impl Profile {
    // Preserve old vault and pin keys for all direct connections.
    pub fn target(&self) -> Option<String> {
        let endpoint = self.endpoint()?;
        Some(match self.route.method {
            Method::Direct => endpoint,
            Method::Ssh => format!("ssh/{}/{endpoint}", self.route.via),
            Method::Gateway => format!("rdg/{}/{endpoint}", self.route.via),
        })
    }
    pub fn certificate_name(&self, gateway: bool) -> Option<String> {
        if gateway {
            let (host, port) = self.route.gateway()?;
            Some(format!("RD Gateway · {host}:{port}"))
        } else {
            self.target()
        }
    }
}

// OpenSSH -W is a single byte stream. No general-purpose proxy or port
// forwarding service is left listening. The two ends are paired and checked
// before launching the child and the listener is dropped immediately.
pub(crate) fn pair() -> io::Result<(TcpStream, TcpStream)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let client =
        TcpStream::connect_timeout(&listener.local_addr()?, std::time::Duration::from_secs(2))?;
    let (bridge, peer) = listener.accept()?;
    if peer != client.local_addr()? || client.peer_addr()? != bridge.local_addr()? {
        return Err(io::ErrorKind::ConnectionRefused.into());
    }
    client.set_nodelay(true)?;
    bridge.set_nodelay(true)?;
    Ok((client, bridge))
}

fn command(p: &Profile) -> Result<Command, &'static str> {
    p.route.validate(p)?;
    if p.route.method != Method::Ssh {
        return Err(INVALID);
    }
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let path = std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or(SSH_FAILED)?);
        let mut cmd = Command::new(path.join("System32/OpenSSH/ssh.exe"));
        cmd.creation_flags(0x08000000);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = Command::new("/usr/bin/ssh");
    cmd.args([
        "-T",
        "-oBatchMode=yes",
        "-oStrictHostKeyChecking=yes",
        "-oForwardAgent=no",
        "-oClearAllForwardings=yes",
        "-oExitOnForwardFailure=yes",
        "-oPermitLocalCommand=no",
        "-oControlPath=none",
        "-oConnectTimeout=10",
        "-oServerAliveInterval=15",
        "-oServerAliveCountMax=3",
        "-W",
    ])
    .arg(p.endpoint().ok_or(INVALID)?)
    .arg(&p.route.via);
    Ok(cmd)
}

pub struct Tunnel {
    child: Child,
    bridge: TcpStream,
    pumps: Vec<thread::JoinHandle<()>>,
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.bridge.shutdown(Shutdown::Both);
        let _ = self.child.kill();
        let _ = self.child.wait();
        for join in self.pumps.drain(..) {
            if join.is_finished() {
                let _ = join.join();
            }
        }
    }
}
impl Tunnel {
    fn connect(mut cmd: Command) -> io::Result<(Self, TcpStream)> {
        let (client, bridge) = pair()?;
        let child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut guard = Self {
            child,
            bridge,
            pumps: vec![],
        };
        let mut input = guard.child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut output = guard.child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut tx = guard.bridge.try_clone()?;
        let mut rx = guard.bridge.try_clone()?;
        guard.pumps.push(thread::Builder::new().spawn(move || {
            let _ = io::copy(&mut rx, &mut input);
            let _ = rx.shutdown(Shutdown::Both);
        })?);
        guard.pumps.push(thread::Builder::new().spawn(move || {
            let _ = io::copy(&mut output, &mut tx);
            let _ = tx.shutdown(Shutdown::Both);
        })?);
        Ok((guard, client))
    }
    pub fn open(p: &Profile) -> anyhow::Result<Option<(Self, TcpStream)>> {
        if p.route.method != Method::Ssh {
            return Ok(None);
        }
        let cmd = command(p).map_err(|msg| anyhow::anyhow!("{}", tr(msg)))?;
        Self::connect(cmd)
            .map(Some)
            .map_err(|_| anyhow::anyhow!("{}", tr(SSH_FAILED)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> Profile {
        Profile {
            server: "private.test:3390".into(),
            username: "user".into(),
            nla: true,
            credential_id: Some("0".repeat(32)),
            ..Default::default()
        }
    }
    #[test]
    fn forwarded_identity_is_separate_and_not_an_argument_injection() {
        let mut p = profile();
        let direct = crate::vault::key(&p).unwrap();
        assert_eq!(p.endpoint(), p.target());
        p.route.method = Method::Ssh;
        for bad in [
            "",
            "-oProxyCommand=bad",
            "a/b",
            "a b",
            "alias\nother",
            "ssh://x",
            "evil@other",
            "%h",
        ] {
            p.route.via = bad.into();
            assert!(command(&p).is_err());
        }
        p.route.via = "my-bastion".into();
        let ssh = crate::vault::key(&p).unwrap();
        assert_ne!(direct, ssh);
        let cmd = command(&p).unwrap();
        let args: Vec<_> = cmd.get_args().map(|x| x.to_str().unwrap()).collect();
        assert_eq!(
            &args[args.len() - 3..],
            ["-W", "private.test:3390", "my-bastion"]
        );
        assert!(args.contains(&"-oStrictHostKeyChecking=yes"));
        p.route.review = true;
        assert_eq!(p.route.validate(&p), Err(REVIEW));
        p.route.review = false;
        p.route.method = Method::Gateway;
        assert_ne!(crate::vault::key(&p).unwrap(), ssh);
        assert_ne!(p.certificate_name(false), p.certificate_name(true));
        assert_eq!(p.route.gateway(), Some(("my-bastion".into(), 443)));
        p.route.via = "[::1]:9443".into();
        assert_eq!(p.route.gateway(), Some(("::1".into(), 9443)));
        p.engine = Engine::IronRDP;
        assert!(p.route.validate(&p).is_err());
        p.engine = Engine::FreeRDP;
        p.nla = false;
        assert!(p.route.validate(&p).is_err());
        p.nla = true;
        for bad in ["gateway:0", "gateway:65536", "gateway/path", "host:389:1"] {
            p.route.via = bad.into();
            assert!(p.route.validate(&p).is_err());
        }
    }

    #[cfg(feature = "test-desktop")]
    #[test]
    fn gateway_asks_for_its_own_certificate_without_bypassing_to_rdp() {
        use crate::{
            exercise::fixture,
            session::{self, Notice},
        };
        use std::time::Duration;
        if !crate::native::available() {
            return;
        }
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let gateway = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let destination = TcpListener::bind("127.0.0.1:0").unwrap();
                destination.set_nonblocking(true).unwrap();
                let mut p = profile();
                p.server = destination.local_addr().unwrap().to_string();
                p.route = Route {
                    method: Method::Gateway,
                    via: gateway.local_addr().unwrap().to_string(),
                    review: false,
                };
                let (tls, pin, _) = fixture::local_tls().unwrap();
                let expected = pin
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(":");
                let task = tokio::spawn(async move {
                    while let Ok((socket, _)) = gateway.accept().await {
                        let tls = tls.clone();
                        tokio::spawn(async move {
                            if let Ok(_stream) = tls.accept(socket).await {
                                tokio::time::sleep(Duration::from_secs(3)).await;
                            }
                        });
                    }
                });
                let link =
                    session::start(p, zeroize::Zeroizing::new("dummy".into()), (800, 600), None);
                tokio::time::timeout(Duration::from_secs(12), async {
                    let mut offered = false;
                    loop {
                        if let Ok(notice) = link.notices.try_recv() {
                            match notice {
                                Notice::Certificate(fingerprint, reply, gateway) => {
                                    assert!(gateway);
                                    assert_eq!(fingerprint, expected);
                                    offered = true;
                                    reply.send(false).unwrap();
                                }
                                Notice::End(e) => {
                                    assert!(offered, "{e}");
                                    break;
                                }
                                Notice::Fallback => unreachable!(),
                            }
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
                assert_eq!(
                    destination.accept().unwrap_err().kind(),
                    io::ErrorKind::WouldBlock
                );
                task.abort();
            });
    }
}
