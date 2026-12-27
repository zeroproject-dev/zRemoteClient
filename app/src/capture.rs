//! Per-tab recording of the RDP framebuffer, independent of focus, OS capture and audio.
mod avi;
use crate::{App, screen::Frame, tr};
use anyhow::{Context, Result, ensure};
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub enum Action {
    Snapshot,
    Toggle,
    Folder,
}
#[derive(Default)]
pub struct Capture {
    still: Option<JoinHandle<Result<PathBuf>>>,
    video: Option<(mpsc::Sender<()>, JoinHandle<Result<PathBuf>>)>,
    stopping: bool,
    pub status: Option<Result<PathBuf, &'static str>>,
}
type Desktop = Arc<Mutex<Frame>>;
fn folder() -> Result<PathBuf> {
    #[cfg(feature = "test-desktop")]
    if std::env::args().any(|s| s == "--verificar") {
        return Ok(
            PathBuf::from(std::env::var_os("ZRC_TEST_OUTPUT").context("output")?).join("captures"),
        );
    }
    let base = directories::BaseDirs::new().context("home")?;
    Ok(base
        .home_dir()
        .join(crate::identity::STORAGE)
        .join("Captures"))
}
fn destination(dir: &Path, ext: &str) -> Result<(PathBuf, File)> {
    std::fs::create_dir_all(dir)?;
    let now = time::OffsetDateTime::now_utc();
    let base = format!(
        "RDP-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}",
        now.year(),
        now.month() as u8,
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
        now.millisecond()
    );
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    for n in 0..100 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        let path = dir.join(format!("{base}{suffix}.{ext}"));
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("filename")
}
fn rgb(frame: &Desktop, last: Option<u64>) -> Result<Option<(u64, RgbImage)>> {
    let (serial, [w, h], bytes) = {
        let f = frame.lock().map_err(|_| anyhow::anyhow!("frame"))?;
        if f.retry != 0 || f.pixels().is_empty() || f.serial == 0 || Some(f.serial) == last {
            return Ok(None);
        }
        (f.serial, f.size, f.pixels().to_vec())
    };
    let mut data = Vec::with_capacity(bytes.len() / 4 * 3);
    for bgra in bytes.as_chunks::<4>().0 {
        data.extend_from_slice(&[bgra[2], bgra[1], bgra[0]])
    }
    Ok(Some((
        serial,
        RgbImage::from_raw(w, h, data).context("dimensions")?,
    )))
}
fn snapshot(frame: &Desktop, dir: &Path) -> Result<PathBuf> {
    let (_, image) = rgb(frame, None)?.context("desktop")?;
    let (path, mut file) = destination(dir, "png")?;
    if let Err(e) = image.write_to(&mut file, image::ImageFormat::Png) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(e.into());
    }
    Ok(path)
}
fn fit(image: RgbImage, [w, h]: [u32; 2]) -> RgbImage {
    if image.dimensions() == (w, h) {
        return image;
    }
    let scale = (w as f64 / image.width() as f64).min(h as f64 / image.height() as f64);
    let iw = ((image.width() as f64 * scale).round() as u32).clamp(1, w);
    let ih = ((image.height() as f64 * scale).round() as u32).clamp(1, h);
    let resized = image::imageops::resize(&image, iw, ih, image::imageops::FilterType::Triangle);
    let mut canvas = RgbImage::new(w, h);
    image::imageops::replace(
        &mut canvas,
        &resized,
        ((w - iw) / 2).into(),
        ((h - ih) / 2).into(),
    );
    canvas
}
fn record(frame: &Desktop, dir: &Path, stop: mpsc::Receiver<()>) -> Result<PathBuf> {
    let (serial, first) = rgb(frame, None)?.context("desktop")?;
    let start = Instant::now();
    let scale = (1920. / first.width() as f64)
        .min(1080. / first.height() as f64)
        .min(1.);
    let size = [first.width(), first.height()].map(|v| ((v as f64 * scale).round() as u32).max(1));
    let (path, file) = destination(dir, "avi")?;
    let mut video = avi::Video::new(file, size)?;
    let mut current = Some((serial, first));
    let mut last = None;
    let mut bytes = vec![];
    let mut count = 0u64;
    let mut full = false;
    let tick = Duration::from_millis(1000 / u64::from(avi::FPS));
    loop {
        bytes.clear();
        if let Some((serial, image)) = current.take() {
            let out = fit(image, size);
            JpegEncoder::new_with_quality(&mut bytes, 84).encode_image(&out)?;
            last = Some(serial);
        }
        if !video.push(&bytes)? {
            full = true;
            break;
        }
        count += 1;
        let target = start.elapsed().as_millis() as u64 / tick.as_millis() as u64;
        while count < target {
            if !video.push(&[])? {
                full = true;
                break;
            }
            count += 1;
        }
        if full {
            break;
        }
        let wait = (tick * (count as u32)).saturating_sub(start.elapsed());
        if !matches!(
            stop.recv_timeout(wait),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            break;
        }
        current = rgb(frame, last)?;
    }
    video.finish()?;
    ensure!(!full, "limit");
    Ok(path)
}
fn show_folder() -> Result<()> {
    let path = folder()?;
    std::fs::create_dir_all(&path)?;
    #[cfg(windows)]
    let opener = PathBuf::from(std::env::var_os("WINDIR").context("windows")?).join("explorer.exe");
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let opener = "/usr/bin/xdg-open";
    let mut child = std::process::Command::new(opener).arg(path).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
impl Capture {
    pub fn active(&self) -> bool {
        self.video.is_some()
    }
    pub fn label(&self) -> &'static str {
        tr(if self.stopping {
            "Finalizando…"
        } else if self.active() {
            "Detener grabación"
        } else {
            "Grabar sesión"
        })
    }
    pub fn stop(&mut self) {
        if let Some((tx, _)) = &self.video {
            self.stopping = true;
            let _ = tx.send(());
        }
    }
    fn complete(&mut self, job: JoinHandle<Result<PathBuf>>) {
        self.status = Some(match job.join() {
            Ok(Ok(path)) => Ok(path),
            Ok(Err(e)) if e.to_string() == "limit" => {
                Err("Grabación guardada al alcanzar el límite.")
            }
            _ => Err("No se pudo guardar la captura. Comprueba el espacio disponible."),
        });
    }
    pub fn poll(&mut self) -> bool {
        if self.still.as_ref().is_some_and(|job| job.is_finished()) {
            let job = self.still.take().unwrap();
            self.complete(job);
        }
        if self
            .video
            .as_ref()
            .is_some_and(|(_, job)| job.is_finished())
        {
            let (_, job) = self.video.take().unwrap();
            self.complete(job);
            self.stopping = false;
            return true;
        }
        false
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
        if let Some((_, job)) = self.video.take() {
            let _ = job.join();
        }
        if let Some(job) = self.still.take() {
            let _ = job.join();
        }
    }
}
impl App {
    pub fn capture_session(&mut self, id: u64, action: Action) {
        let Some(tab) = self.current().filter(|t| t.id == id && t.live()) else {
            return;
        };
        let c = &mut tab.capture;
        match action {
            Action::Snapshot if c.still.is_none() => {
                let frame = tab.link.frame.clone();
                c.status = None;
                c.still = Some(std::thread::spawn(move || snapshot(&frame, &folder()?)));
            }
            Action::Toggle if c.active() => c.stop(),
            Action::Toggle => {
                let (tx, rx) = mpsc::channel();
                let frame = tab.link.frame.clone();
                c.status = None;
                c.video = Some((
                    tx,
                    std::thread::spawn(move || record(&frame, &folder()?, rx)),
                ));
            }
            Action::Folder if show_folder().is_err() => {
                c.status = Some(Err("No se pudo abrir la carpeta."))
            }
            _ => {}
        }
        if !self.panel {
            self.leave_editor();
            self.release();
            self.panel = true;
            self.switcher = false;
        }
        self.track_visibility();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_video_stays_with_the_tab_and_finalizes_with_an_index() {
        use crate::{App, Message, Preferences, routing_tests};
        let mut app = App::empty(Preferences::default());
        let _inputs = routing_tests::add(&mut app, 7);
        let frame = app.tabs[0].link.frame.clone();
        frame
            .lock()
            .unwrap()
            .packed([32, 24], [0, 0, 32, 24], vec![0xff0a141e; 32 * 24])
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = snapshot(&frame, dir.path()).unwrap();
        assert_eq!(
            image::open(file).unwrap().into_rgb8().get_pixel(1, 1).0,
            [10, 20, 30]
        );
        let (tx, rx) = mpsc::channel();
        let path = dir.path().to_owned();
        let worker = frame.clone();
        app.tabs[0].capture.video =
            Some((tx, std::thread::spawn(move || record(&worker, &path, rx))));
        let _ = app.update(Message::Transfer(7));
        let child = *app.windows.keys().next().unwrap();
        assert!(app.windows[&child].tabs[0].capture.active());
        std::thread::sleep(Duration::from_millis(160));
        frame
            .lock()
            .unwrap()
            .packed([64, 36], [0, 0, 64, 36], vec![0xff668844; 64 * 36])
            .unwrap();
        let _ = app.update(Message::Child(child, Box::new(Message::Transfer(7))));
        std::thread::sleep(Duration::from_millis(190));
        let media = &mut app.tabs[0].capture;
        assert!(media.active());
        media.stop();
        let (_, handle) = media.video.take().unwrap();
        let path = handle.join().unwrap().unwrap();
        let data = std::fs::read(path).unwrap();
        let word = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!(&data[0..4], b"RIFF");
        assert_eq!(word(4) + 8, data.len());
        assert_eq!(&data[220..224], b"movi");
        let index = 220 + word(216);
        assert_eq!(&data[index..index + 4], b"idx1");
        assert_eq!(word(index + 4), word(48) * 16);
        let mut frames = 0;
        for entry in (index + 8..data.len()).step_by(16) {
            let offset = 220 + word(entry + 8);
            let size = word(entry + 12);
            if size == 0 {
                continue;
            }
            let img = image::load_from_memory(&data[offset + 8..offset + 8 + size]).unwrap();
            assert_eq!((img.width(), img.height()), (32, 24));
            frames += 1;
        }
        assert_eq!(frames, 2);
    }
}
