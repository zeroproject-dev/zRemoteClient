//! One borderless AppKit window spanning displays in a shared Space.
//! Only the UI thread touches AppKit. FreeRDP polls a snapshot in points.
use super::{Layout, Screen, Watch, flip};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationPresentationOptions as Options, NSScreen};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Snapshot {
    taken: Option<Instant>,
    screens: Option<Vec<Screen>>,
}

static OUTPUTS: Mutex<Snapshot> = Mutex::new(Snapshot {
    taken: None,
    screens: None,
});

pub fn snapshot() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let now = Instant::now();
    if OUTPUTS
        .lock()
        .unwrap()
        .taken
        .is_some_and(|last| now.duration_since(last) < Duration::from_millis(500))
    {
        return;
    }
    // Never keep the mutex while calling into the OS.
    let screens = if NSScreen::screensHaveSeparateSpaces(mtm) {
        None
    } else {
        let displays = NSScreen::screens(mtm);
        let primary = displays.firstObject().map(|s| s.frame().size.height as i32);
        primary.and_then(|height| {
            displays
                .iter()
                .map(|screen| {
                    let frame = screen.frame();
                    flip(
                        Screen {
                            x: frame.origin.x as i32,
                            y: frame.origin.y as i32,
                            width: frame.size.width as i32,
                            height: frame.size.height as i32,
                        },
                        height,
                    )
                })
                .collect()
        })
    };
    *OUTPUTS.lock().unwrap() = Snapshot {
        taken: Some(now),
        screens,
    };
}

pub(super) fn supported() -> bool {
    OUTPUTS.lock().unwrap().screens.is_some()
}

pub(super) fn local() -> Vec<Screen> {
    OUTPUTS.lock().unwrap().screens.clone().unwrap_or_default()
}

fn rect(layout: &Layout) -> Option<NSRect> {
    let frame = flip(layout.bounds, layout.screens.first()?.height)?;
    Some(NSRect::new(
        NSPoint::new(frame.x.into(), frame.y.into()),
        NSSize::new(frame.width.into(), frame.height.into()),
    ))
}

fn presentation() -> Options {
    Options::AutoHideDock | Options::AutoHideMenuBar
}

pub struct Restore {
    number: isize,
    original: NSRect,
    watch: Watch,
    sampled: Option<Instant>,
    owns_options: bool,
}

pub fn enter(number: isize, size: [u32; 2]) -> Option<Restore> {
    let mtm = MainThreadMarker::new()?;
    let app = NSApplication::sharedApplication(mtm);
    let window = app.windowWithWindowNumber(number)?;
    let layout = Layout::local().ok()?;
    let bounds = layout.bounds;
    if number <= 0 || !window.isKeyWindow() || size != [bounds.width as u32, bounds.height as u32] {
        return None;
    }
    let target = rect(&layout)?;
    let original = window.frame();
    let mut restore = Restore {
        number,
        original,
        watch: Watch::new(layout),
        sampled: OUTPUTS.lock().unwrap().taken,
        owns_options: false,
    };
    restore.present(&app, true);
    window.setFrame_display(target, true);
    if window.frame() != target {
        restore.leave(number);
        return None;
    }
    Some(restore)
}

impl Restore {
    fn present(&mut self, app: &NSApplication, active: bool) {
        let current = app.presentationOptions();
        if self.owns_options && current != presentation() {
            self.owns_options = false;
        }
        if active && current.is_empty() {
            app.setPresentationOptions(presentation());
            self.owns_options = true;
        } else if !active && self.owns_options {
            app.setPresentationOptions(Options::empty());
            self.owns_options = false;
        }
    }

    pub fn refresh(&mut self, number: isize) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let sampled = OUTPUTS.lock().unwrap().taken;
        if self.number != number || sampled == self.sampled {
            return;
        }
        self.sampled = sampled;
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = app.windowWithWindowNumber(number) else {
            self.present(&app, false);
            return;
        };
        self.present(&app, window.isKeyWindow());
        if !window.isMiniaturized()
            && let Some(layout) = self.watch.observe(Layout::current().ok())
            && let Some(frame) = rect(layout)
        {
            window.setFrame_display(frame, true);
        }
    }

    pub fn leave(mut self, number: isize) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        self.present(&app, false);
        if number == self.number
            && let Some(window) = app.windowWithWindowNumber(number)
        {
            window.setFrame_display(self.original, true);
            if window.screen().is_none() {
                window.center();
            }
        }
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        if self.owns_options
            && let Some(mtm) = MainThreadMarker::new()
        {
            self.present(&NSApplication::sharedApplication(mtm), false);
        }
    }
}
