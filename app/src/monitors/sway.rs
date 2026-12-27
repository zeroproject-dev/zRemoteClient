//! Only Sway IPC can request a global fullscreen on Sway/Wayland. An
//! xdg_toplevel fullscreen request would move us back to a single output.
use super::{Layout, Screen};
use serde::Deserialize;
use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::PathBuf,
    sync::OnceLock,
    time::Duration,
};

fn socket() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        if !["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|s| std::env::var_os(s).is_some_and(|v| !v.is_empty()))
        {
            return None;
        }
        let path = PathBuf::from(std::env::var_os("SWAYSOCK")?);
        let info = fs::symlink_metadata(&path).ok()?;
        (path.is_absolute()
            && info.file_type().is_socket()
            && info.uid() == fs::metadata("/proc/self").ok()?.uid())
        .then_some(path)
    })
    .as_ref()
}

pub(super) fn available() -> bool {
    socket().is_some()
}

// Sway IPC uses the i3 header with native-endian 32-bit fields. Limit the
// response and time spent waiting for the compositor. Never log window data.
fn request<T: for<'a> Deserialize<'a>>(kind: u32, body: &str) -> Option<T> {
    let mut conn = UnixStream::connect(socket()?).ok()?;
    let limit = Some(Duration::from_millis(120));
    conn.set_read_timeout(limit).ok()?;
    conn.set_write_timeout(limit).ok()?;
    let mut header = [0; 14];
    header[..6].copy_from_slice(b"i3-ipc");
    header[6..10].copy_from_slice(&u32::try_from(body.len()).ok()?.to_ne_bytes());
    header[10..].copy_from_slice(&kind.to_ne_bytes());
    conn.write_all(&header).ok()?;
    conn.write_all(body.as_bytes()).ok()?;
    conn.read_exact(&mut header).ok()?;
    if &header[..6] != b"i3-ipc" || header[10..] != kind.to_ne_bytes() {
        return None;
    }
    let size = u32::from_ne_bytes(header[6..10].try_into().ok()?) as usize;
    if size > 2 * 1024 * 1024 {
        return None;
    }
    let mut bytes = vec![0; size];
    conn.read_exact(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[derive(Deserialize)]
struct Output {
    active: bool,
    rect: Rect,
}
#[derive(Deserialize)]
struct Rect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

fn relative(outputs: Vec<Output>) -> Option<Vec<Screen>> {
    // Sway exposes a single logical coordinate space even with mixed scale.
    // Use the leftmost, then topmost, so focusing a window never changes RDP
    // monitor order. Validate before passing any coordinates to FreeRDP.
    let active: Vec<_> = outputs
        .into_iter()
        .filter(|o| o.active)
        .map(|o| o.rect)
        .collect();
    let origin = active.iter().min_by_key(|r| (r.x, r.y))?;
    active
        .iter()
        .map(|r| {
            Some(Screen {
                x: r.x.checked_sub(origin.x)?,
                y: r.y.checked_sub(origin.y)?,
                width: r.width,
                height: r.height,
            })
        })
        .collect()
}

pub(super) fn screens() -> Option<Vec<Screen>> {
    relative(request(3, "")?)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Node {
    id: u64,
    pid: Option<u32>,
    focused: bool,
    fullscreen_mode: u8,
    nodes: Vec<Node>,
    floating_nodes: Vec<Node>,
}
impl Node {
    fn ours(&self, pid: u32) -> Option<u64> {
        if self.focused && self.pid == Some(pid) && self.id != 0 && self.fullscreen_mode == 0 {
            return Some(self.id);
        }
        self.nodes
            .iter()
            .chain(&self.floating_nodes)
            .find_map(|n| n.ours(pid))
    }
}

#[derive(Deserialize)]
struct Reply {
    success: bool,
}

pub(crate) struct Restore(u64);
impl Restore {
    fn change(&self, enable: bool) -> Option<()> {
        let pid = std::process::id();
        let mode = if enable { "enable global" } else { "disable" };
        // Both criteria are local integers. A different process (even after
        // a window closes or loses focus) must never receive this command.
        let cmd = format!("[con_id={} pid={pid}] fullscreen {mode}", self.0);
        let result: Vec<Reply> = request(0, &cmd)?;
        (result.len() == 1 && result[0].success).then_some(())
    }
    pub(super) fn leave(self) {
        let _ = self.change(false);
    }
}
pub(super) fn enter(size: [u32; 2]) -> Option<Restore> {
    let (w, h) = Layout::checked(screens()?).ok()?.size();
    if size != [u32::from(w), u32::from(h)] {
        return None;
    }
    let node = request::<Node>(4, "")?;
    let restore = Restore(node.ours(std::process::id())?);
    restore.change(true)?;
    Some(restore)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_targets_our_focused_window() {
        let tree: Node = serde_json::from_str(
            r#"{"nodes":[{"pid":8,"id":81}],"floating_nodes":[{"id":42,"pid":9,"focused":true}]}"#,
        )
        .unwrap();
        assert_eq!(tree.ours(8), None);
        assert_eq!(tree.ours(9), Some(42));
    }
    #[test]
    fn logical_coordinates_ignore_inactive_outputs_and_focus() {
        let output = |x, y, active| Output {
            active,
            rect: Rect {
                x,
                y,
                width: 1024,
                height: 768,
            },
        };
        let layout = Layout::checked(
            relative(vec![
                output(0, -120, true),
                output(-1024, 0, true),
                output(2200, 0, false),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(layout.size(), (2048, 888));
        assert_eq!(layout.screens[1].y, -120);
        assert!(relative(vec![output(i32::MIN, 0, true), output(0, 0, true)]).is_none());
    }
}
