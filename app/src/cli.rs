//! Resolve local startup arguments before looking up a credential.
//! Passwords and certificate exceptions are never command-line options.
use super::*;

const USAGE: &str = concat!(
    env!("ZRC_PRODUCT"),
    " /v:host[:port] [/u:user] [/f] [--tls]  ·  --profile \"name\"  ·  file.rdp"
);

enum Target {
    Saved(usize),
    Form(Profile),
    Direct(Profile),
}

fn parse(
    args: impl IntoIterator<Item = String>,
    saved: &[Profile],
) -> Result<(Target, bool), &'static str> {
    let mut args = args.into_iter();
    let (mut host, mut name, mut user, mut file) = (None, None, None, None);
    let (mut full, mut tls) = (false, false);
    while let Some(arg) = args.next() {
        let lower = arg.to_ascii_lowercase();
        match lower.as_str() {
            "/f" | "--fullscreen" => full = true,
            "--tls" => tls = true,
            "--profile" if name.is_none() => name = Some(args.next().ok_or(USAGE)?),
            "--connect" if host.is_none() => host = Some(args.next().ok_or(USAGE)?),
            "--user" if user.is_none() => user = Some(args.next().ok_or(USAGE)?),
            s if s.starts_with("/v:") && host.is_none() => host = Some(arg[3..].into()),
            s if s.starts_with("/u:") && user.is_none() => user = Some(arg[3..].into()),
            s if s.ends_with(".rdp") && file.is_none() && !s.starts_with('-') => file = Some(arg),
            _ => return Err(USAGE),
        }
    }
    if host.is_some() as u8 + name.is_some() as u8 + file.is_some() as u8 != 1
        || (host.is_none() && (tls || user.is_some()))
        || user.as_ref().is_some_and(|s: &String| s.trim().is_empty())
    {
        return Err(USAGE);
    }
    if let Some(path) = file {
        let mut entries =
            profiles::import(&path, &[]).map_err(|_| "No se pudo abrir el archivo RDP.")?;
        if entries.len() != 1 {
            return Err(USAGE);
        }
        return Ok((Target::Form(entries.remove(0)), full));
    }
    let mut p = blank();
    let endpoint = if let Some(host) = host {
        p.server = host;
        p.name = p.server.clone();
        p.nla = !tls;
        p.username = user.clone().unwrap_or_default();
        Some(p.endpoint().ok_or(USAGE)?)
    } else {
        None
    };
    let mut matches = saved.iter().enumerate().filter(|(_, s)| {
        if let Some(name) = &name {
            !name.trim().is_empty() && s.name.eq_ignore_ascii_case(name)
        } else {
            s.endpoint() == endpoint
                && user.as_ref().is_none_or(|u| s.username == *u)
                && (!tls || !s.nla)
        }
    });
    if let Some((index, _)) = matches.next() {
        if matches.next().is_some() {
            return Err("Hay varios perfiles. Indica el nombre con --profile o el usuario con /u.");
        }
        return Ok((Target::Saved(index), full));
    }
    if name.is_some() {
        return Err("No se encontró el perfil solicitado.");
    }
    Ok((
        if tls && user.is_none() {
            Target::Direct(p)
        } else {
            Target::Form(p)
        },
        full,
    ))
}

pub fn launch(app: &mut App) -> Job {
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    if args.is_empty() || cfg!(any(test, feature = "test-desktop")) {
        return Task::none();
    }
    let (target, full) = match parse(args, &app.saved) {
        Ok(v) => v,
        Err(e) => {
            app.feedback = Some((tr(e).to_owned(), true));
            return Task::none();
        }
    };
    let window = if full { app.fullscreen() } else { Task::none() };
    let connect = match target {
        Target::Saved(i) if !app.saved[i].nla && app.saved[i].username.is_empty() => {
            app.spawn(app.saved[i].clone(), Zeroizing::default(), None);
            Task::none()
        }
        Target::Saved(i) => app.connect_saved(i),
        Target::Form(p) => app.open_form(p, None),
        Target::Direct(p) => {
            app.spawn(p, Zeroizing::default(), None);
            Task::none()
        }
    };
    Task::batch([window, connect])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn resolve(args: &[&str], saved: &[Profile]) -> Result<(Target, bool), &'static str> {
        parse(args.iter().map(|s| s.to_string()), saved)
    }
    #[test]
    fn resolves_existing_profiles_without_overriding_identity() {
        let p = Profile {
            name: "Office".into(),
            server: "PC".into(),
            username: "a".into(),
            nla: true,
            ..Default::default()
        };
        let mut second = p.clone();
        second.username = "b".into();
        let saved = [p, second];
        assert!(resolve(&["/v:pc"], &saved).is_err());
        assert!(matches!(
            resolve(&["/V:pc:3389", "/u:b", "/f"], &saved),
            Ok((Target::Saved(1), true))
        ));
        assert!(matches!(
            resolve(&["--profile", "Office"], &saved[..1]),
            Ok((Target::Saved(0), false))
        ));
        assert!(resolve(&["--profile", "Office", "--tls"], &saved).is_err());
    }
    #[test]
    fn requires_explicit_tls_for_new_direct_target() {
        assert!(
            matches!(resolve(&["--connect","[::1]:3390"],&[]),Ok((Target::Form(p),false)) if p.nla)
        );
        assert!(matches!(resolve(&["/v:pc","--tls"],&[]),Ok((Target::Direct(p),false)) if !p.nla));
        for arg in [
            "/p:invalid",
            "/v:",
            "/v:pc:99999",
            "/v:user@host",
            "--password",
        ] {
            assert!(resolve(&[arg], &[]).is_err())
        }
    }
}
