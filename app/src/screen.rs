use crate::{
    Message,
    pointer::{self, Cursor},
    session::Input,
};
use anyhow::{Result, ensure};
use iced::{
    Element, Event, Fill, Rectangle, mouse,
    wgpu::*,
    widget::{Shader, container, responsive, shader},
};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

#[cfg(all(windows, feature = "test-desktop"))]
pub static TEXTURE_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

const HIDDEN_GRACE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct Frame {
    pub size: [u32; 2],
    pixels: Vec<u32>,
    hidden_until: Option<Instant>,
    pub suspended: bool,
    retired: bool,
    dirty: Option<[u32; 4]>,
    pub serial: u64,
    pub retry: usize,
    pub fixed_size: Option<(u16, u16)>,
    pub all_screens: bool,
    pub microphone_failed: bool,
    #[cfg(feature = "test-desktop")]
    pub lab_layout: Option<crate::monitors::Layout>,
    pub rtt: u64,
    pub tuner: crate::limits::Tuner,
    pub traffic: Option<(u64, u64)>,
    pub mbps: Option<(f64, f64)>,
    fps: u16,
    next_upload: Option<Instant>,
    pub gfx: i32,
    pub video: crate::video::Counters,
    presented: u64,
    decoded: u64,
    baseline: Option<(Instant, u64, u64)>,
    pub rates: Option<(f64, f64)>,
    pub cursor: Option<Cursor>,
    #[cfg(feature = "test-desktop")]
    pub meter: crate::trial::Meter,
}
impl Frame {
    pub fn reconnect(&mut self, retry: usize) {
        if !self.retired {
            *self = Self {
                retry,
                fixed_size: self.fixed_size,
                all_screens: self.all_screens,
                hidden_until: self.hidden_until,
                ..Self::default()
            };
        }
    }
    pub fn target_fps(&self) -> u16 {
        self.fps
    }
    // Keep the CPU desktop current between presentations. The UI schedules
    // one trailing wake for the final patch, even if the server goes idle.
    pub fn pace(&mut self, fps: u16, now: Instant) -> Option<Instant> {
        if self.fps != fps {
            self.fps = fps;
            self.next_upload = None;
        }
        self.next_upload
            .filter(|at| self.visible() && self.dirty.is_some() && *at > now)
    }
    fn upload(&mut self, now: Instant, fresh: bool) -> Option<[u32; 4]> {
        if !fresh && self.next_upload.is_some_and(|at| now < at) {
            return None;
        }
        let rect = self.dirty.take()?;
        let period = Duration::from_secs_f64(1.0 / f64::from(self.fps.max(1)));
        // Preserve the cadence across vsync/timer jitter without accumulating
        // missed frames or a burst of catch-up work after a static desktop.
        let late = self
            .next_upload
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        let jitter = if late < period {
            late.min(period / 2)
        } else {
            Duration::ZERO
        };
        self.next_upload = Some(now + period - jitter);
        self.presented += 1;
        Some(rect)
    }
    pub fn sample(&mut self, now: Instant, totals: (u64, u64)) {
        if let Some((at, frames, bytes)) = self.baseline {
            let seconds = now.duration_since(at).as_secs_f64();
            if seconds < 0.95 {
                return;
            }
            if let Some((rx, tx)) = self.traffic {
                let rate = |n: u64| n as f64 * 8. / (seconds * 1_000_000.);
                self.mbps = Some((
                    rate(totals.0.saturating_sub(rx)),
                    rate(totals.1.saturating_sub(tx)),
                ));
            }
            self.rates = Some((
                (self.presented - frames) as f64 / seconds,
                (self.decoded - bytes) as f64 / seconds,
            ));
        }
        self.traffic = Some(totals);
        self.baseline = Some((now, self.presented, self.decoded));
    }
    pub fn retire(&mut self) {
        *self = Self {
            retired: true,
            ..Default::default()
        };
    }
    pub fn visibility(&mut self, visible: bool, now: Instant) -> Option<Instant> {
        if self.retired {
            return None;
        }
        if visible {
            if self.hidden_until.take().is_some() {
                // Do not average the first visible sample over a hidden interval.
                self.baseline = None;
                self.mbps = None;
                self.rates = None;
                self.next_upload = None;
                // Show the latest cursor and pending damage, even if the
                // server is now idle.
                crate::wake();
            }
            return None;
        }
        let at = *self.hidden_until.get_or_insert(now + HIDDEN_GRACE);
        (at > now).then_some(at)
    }
    pub fn visible(&self) -> bool {
        self.hidden_until.is_none() && !self.retired
    }
    fn expired(&self, now: Instant) -> bool {
        self.retired || self.hidden_until.is_some_and(|at| at <= now)
    }
    // Only FreeRDP v5 can restore from its decoder-owned GDI buffer. The
    // worker consumes this transition immediately before switching output.
    pub fn native_transition(&mut self, now: Instant) -> Option<bool> {
        if self.retired || self.size[0] == 0 {
            return None;
        }
        let hide = self.expired(now);
        if hide == self.suspended {
            return None;
        }
        self.suspended = hide;
        if hide {
            self.pixels = Vec::new();
            self.dirty = None;
        }
        Some(hide)
    }
    pub(crate) fn pixels(&self) -> &[u8] {
        bytemuck::cast_slice(&self.pixels)
    }
    pub fn packed(&mut self, size: [u32; 2], rect: [u32; 4], mut pixels: Vec<u32>) -> Result<()> {
        let [w, h] = size;
        let [_, _, rw, rh] = rect;
        ensure!(
            rw.checked_mul(rh).map(|n| n as usize) == Some(pixels.len()),
            "Actualización de pantalla no válida."
        );
        #[cfg(target_endian = "big")]
        pixels.iter_mut().for_each(|v| *v = v.to_le());
        if rect == [0, 0, w, h] && w > 0 && h > 0 && w <= 8192 && h <= 8192 && w * h <= 33554432 {
            // Own IronRDP's full desktop directly instead of copying it.
            if self.retired {
                return Ok(());
            }
            let resized = self.size != size;
            let wake = resized || (self.visible() && self.dirty.is_none());
            self.pixels = std::mem::take(&mut pixels);
            self.size = size;
            self.dirty = Some(rect);
            self.retry = 0;
            self.decoded += u64::from(w * h) * 4;
            self.serial += 1;
            if wake {
                crate::wake()
            }
            return Ok(());
        }
        self.patch(size, rect, |row, line| {
            let start = row * rw as usize;
            line.copy_from_slice(bytemuck::cast_slice(&pixels[start..start + rw as usize]));
        })
    }
    // A renderer in another window may have consumed all the intervening patches.
    pub fn repaint(&mut self) {
        let [w, h] = self.size;
        if w > 0 && h > 0 && !self.pixels.is_empty() {
            self.dirty = Some([0, 0, w, h]);
        }
    }
    #[cfg(feature = "test-desktop")]
    pub fn signature(&self, id: u64) -> Option<(bool, u8, i16)> {
        if self.pixels.is_empty() {
            return None;
        }
        crate::trial::marker(self.size, self.pixels(), id)
    }
    pub fn patch(
        &mut self,
        size: [u32; 2],
        rect: [u32; 4],
        mut fill: impl FnMut(usize, &mut [u8]),
    ) -> Result<()> {
        let [w, h] = size;
        let [x, y, width, height] = rect;
        ensure!(
            w > 0
                && h > 0
                && w <= 8192
                && h <= 8192
                && w * h <= 33554432
                && x < w
                && y < h
                && width <= w - x
                && height <= h - y
                && width > 0
                && height > 0,
            "Región de escritorio fuera de límites."
        );
        if self.retired || self.suspended {
            return Ok(());
        }
        let resized = self.size != size;
        let wake = resized || (self.visible() && self.dirty.is_none());
        if resized || self.pixels.is_empty() {
            self.pixels.resize((w * h) as usize, 0);
            if resized && (width != w || height != h) {
                self.pixels.fill(0);
            }
            if self.pixels.capacity() > 2 * self.pixels.len() {
                self.pixels.shrink_to_fit()
            }
            self.size = size;
            self.dirty = Some([0, 0, w, h]);
        }
        for row in 0..height {
            let start = ((y + row) * w + x) as usize;
            fill(
                row as usize,
                bytemuck::cast_slice_mut(&mut self.pixels[start..start + width as usize]),
            );
        }
        self.dirty = Some(if let Some([l, t, r, b]) = self.dirty {
            [l.min(x), t.min(y), r.max(x + width), b.max(y + height)]
        } else {
            [x, y, x + width, y + height]
        });
        self.retry = 0;
        self.decoded += u64::from(width * height) * 4;
        self.serial += 1;
        if wake {
            crate::wake();
        }
        Ok(())
    }
}

type BufferRef = Arc<Mutex<Frame>>;
#[derive(Clone)]
pub struct Surface {
    pub frame: BufferRef,
    pub size: [u32; 2],
    pub id: u64,
    pub cursor: Cursor,
    #[cfg(feature = "test-desktop")]
    pub test_cursor: bool,
}
impl std::fmt::Debug for Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Surface({})", self.id)
    }
}

pub fn fit(bounds: iced::Size, [w, h]: [u32; 2], stretch: bool) -> iced::Size {
    if stretch {
        return bounds;
    }
    let factor = (bounds.width / w as f32).min(bounds.height / h as f32);
    iced::Size::new((w as f32 * factor).floor(), (h as f32 * factor).floor())
}
pub fn view(surface: Surface, mode: crate::Mode, scale: f32) -> Element<'static, Message> {
    responsive(move |bounds| {
        let size = fit(bounds, surface.size, mode == crate::Mode::Stretch);
        if mode == crate::Mode::Native {
            let [w, h] = surface.size;
            let area = container(
                Shader::new(surface.clone())
                    .width(w as f32 / scale)
                    .height(h as f32 / scale),
            )
            .center_x(bounds.width.max(w as f32 / scale))
            .center_y(bounds.height.max(h as f32 / scale))
            .style(|_| container::Style::default().background(iced::Color::BLACK));
            return iced::widget::scrollable(area)
                .direction(iced::widget::scrollable::Direction::Both {
                    vertical: Default::default(),
                    horizontal: Default::default(),
                })
                .width(Fill)
                .height(Fill)
                .into();
        }
        container(
            Shader::new(surface.clone())
                .width(size.width)
                .height(size.height),
        )
        .center_x(Fill)
        .center_y(Fill)
        .style(|_| container::Style::default().background(iced::Color::BLACK))
        .into()
    })
    .into()
}

#[derive(Debug)]
pub struct Rendered {
    surface: Surface,
    cursor_rect: Option<[f32; 4]>,
}

impl shader::Program<Message> for Surface {
    type State = ();
    type Primitive = Rendered;
    fn draw(&self, _: &(), cursor: mouse::Cursor, bounds: Rectangle) -> Rendered {
        // A deterministic mouse location for offscreen loopback screenshot tests.
        #[cfg(feature = "test-desktop")]
        let cursor = if self.test_cursor {
            mouse::Cursor::Available(bounds.center())
        } else {
            cursor
        };
        let cursor_rect = match (&self.cursor, cursor.position_in(bounds)) {
            (Cursor::Bitmap(shape), Some(position)) => {
                Some(shape.placement(position, bounds.size()))
            }
            _ => None,
        };
        Rendered {
            surface: self.clone(),
            cursor_rect,
        }
    }
    fn mouse_interaction(
        &self,
        _: &(),
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if !cursor.is_over(bounds) {
            mouse::Interaction::None
        } else if !matches!(self.cursor, Cursor::Default) {
            mouse::Interaction::Hidden
        } else {
            mouse::Interaction::Idle
        }
    }
    fn update(
        &self,
        _: &mut (),
        ev: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<shader::Action<Message>> {
        use mouse::{Button as B, Event as E, ScrollDelta};
        let Event::Mouse(ev) = ev else { return None };
        let pos = cursor.position_in(bounds)?;
        let [w, h] = self.size;
        let x = ((pos.x / bounds.width * w as f32) as u32).min(w - 1) as u16;
        let y = ((pos.y / bounds.height * h as f32) as u32).min(h - 1) as u16;
        let flags = match ev {
            E::CursorMoved { .. } => 0x800,
            E::ButtonPressed(b) | E::ButtonReleased(b) => {
                let button = match b {
                    B::Left => 0x1000,
                    B::Right => 0x2000,
                    B::Middle => 0x4000,
                    _ => return None,
                };
                button
                    | if matches!(ev, E::ButtonPressed(_)) {
                        0x8000
                    } else {
                        0
                    }
            }
            E::WheelScrolled { delta } => {
                let (x, y) = match delta {
                    ScrollDelta::Lines { x, y } => (x * 120., y * 120.),
                    ScrollDelta::Pixels { x, y } => (x * 2., y * 2.),
                };
                let (axis, amount) = if x.abs() > y.abs() {
                    (0x400, -x)
                } else {
                    (0x200, y)
                };
                axis | ((amount.round().clamp(-255., 255.) as i16 as u16) & 511)
            }
            _ => return None,
        };
        Some(shader::Action::publish(Message::Pointer(
            self.id,
            Input::Mouse(flags, x, y),
        )))
    }
}

struct Cached {
    source: Weak<Mutex<Frame>>,
    texture: Texture,
    bind: BindGroup,
    sprite: Option<pointer::Sprite>,
}
impl Drop for Cached {
    fn drop(&mut self) {
        self.texture.destroy();
        #[cfg(all(windows, feature = "test-desktop"))]
        TEXTURE_BYTES.fetch_sub(
            self.texture.width() as u64 * self.texture.height() as u64 * 4,
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}
pub struct Gpu {
    pointer: RenderPipeline,
    pipeline: RenderPipeline,
    textures: std::collections::HashMap<u64, Cached>,
    format: TextureFormat,
}
impl shader::Pipeline for Gpu {
    fn trim(&mut self) {
        // Also runs on frames that only draw the catalog or a failure notice.
        let now = Instant::now();
        self.textures.retain(|_, cached| {
            cached.source.upgrade().is_some_and(|source| {
                source
                    .lock()
                    .is_ok_and(|frame| !frame.expired(now) && !frame.pixels.is_empty())
            })
        });
    }
    fn new(d: &Device, _: &Queue, format: TextureFormat) -> Self {
        let module = d.create_shader_module(include_wgsl!("desktop.wgsl"));
        let pipeline = d.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("RDP desktop"),
            layout: None,
            vertex: VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(format.into())],
                compilation_options: Default::default(),
            }),
            multiview: None,
            cache: None,
        });
        Self {
            pipeline,
            pointer: pointer::pipeline(d, format),
            textures: Default::default(),
            format: if format.is_srgb() {
                TextureFormat::Bgra8UnormSrgb
            } else {
                TextureFormat::Bgra8Unorm
            },
        }
    }
}
impl shader::Primitive for Rendered {
    type Pipeline = Gpu;
    fn prepare(&self, gpu: &mut Gpu, d: &Device, q: &Queue, _: &Rectangle, _: &shader::Viewport) {
        let Ok(mut frame) = self.surface.frame.lock() else {
            return;
        };
        let [w, h] = frame.size;
        if frame.pixels.is_empty()
            || w == 0
            || h == 0
            || w > d.limits().max_texture_dimension_2d
            || h > d.limits().max_texture_dimension_2d
        {
            return;
        }
        let fresh = gpu
            .textures
            .get(&self.surface.id)
            .is_none_or(|old| old.texture.width() != w || old.texture.height() != h);
        if fresh {
            let texture = d.create_texture(&TextureDescriptor {
                label: Some("Session BGRA"),
                size: Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: gpu.format,
                usage: TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let bind = d.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &gpu.pipeline.get_bind_group_layout(0),
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::TextureView(
                            &texture.create_view(&Default::default()),
                        ),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::Sampler(&d.create_sampler(&SamplerDescriptor {
                            mag_filter: FilterMode::Linear,
                            min_filter: FilterMode::Linear,
                            ..Default::default()
                        })),
                    },
                ],
            });
            #[cfg(all(windows, feature = "test-desktop"))]
            TEXTURE_BYTES.fetch_add(
                w as u64 * h as u64 * 4,
                std::sync::atomic::Ordering::Relaxed,
            );
            gpu.textures.insert(
                self.surface.id,
                Cached {
                    source: Arc::downgrade(&self.surface.frame),
                    texture,
                    bind,
                    sprite: None,
                },
            );
            frame.dirty = Some([0, 0, w, h]);
        }
        let upload = frame.upload(Instant::now(), fresh);
        #[cfg(feature = "test-desktop")]
        if frame.meter.active && upload.is_some() {
            if frame.meter.loopback && frame.size == [1024, 768] {
                let v = frame.pixels()[(32 * 1024 + 96) * 4];
                frame.meter.sample(i16::from(v));
            } else if let Some((_, _, v)) = frame.signature(self.surface.id) {
                frame.meter.sample(v);
            }
        }
        if let Some([l, t, r, b]) = upload {
            let mut dest = gpu.textures[&self.surface.id].texture.as_image_copy();
            // Avoid a dedicated full-screen staging allocation for large
            // refreshes. Leave small dirty rectangles as a single upload.
            let rows = (2 * 1024 * 1024 / ((r - l) * 4).next_multiple_of(256)).max(1);
            for y in (t..b).step_by(rows as usize) {
                dest.origin = Origin3d { x: l, y, z: 0 };
                q.write_texture(
                    dest,
                    frame.pixels(),
                    TexelCopyBufferLayout {
                        offset: u64::from((y * w + l) * 4),
                        bytes_per_row: Some(w * 4),
                        rows_per_image: None,
                    },
                    Extent3d {
                        width: r - l,
                        height: (b - y).min(rows),
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        drop(frame);
        if fresh && w * h >= 1024 * 1024 {
            // Start uploading the new desktop before preparing the next tile.
            q.submit([]);
        }
        if let (Some(rect), Cursor::Bitmap(bitmap)) = (self.cursor_rect, &self.surface.cursor)
            && let Some(cached) = gpu.textures.get_mut(&self.surface.id)
        {
            pointer::Sprite::prepare(
                &mut cached.sprite,
                d,
                q,
                &gpu.pointer,
                gpu.format.is_srgb(),
                bitmap,
                rect,
            );
        }
    }
    fn draw(&self, gpu: &Gpu, pass: &mut RenderPass<'_>) -> bool {
        if let Some(cached) = gpu.textures.get(&self.surface.id) {
            pass.set_pipeline(&gpu.pipeline);
            pass.set_bind_group(0, &cached.bind, &[]);
            pass.draw(0..3, 0..1);
            if self.cursor_rect.is_some()
                && let Some(sprite) = &cached.sprite
            {
                sprite.draw(&gpu.pointer, pass);
            }
        }
        true
    }
}

#[cfg(test)]
mod pointer_tests {
    use super::*;
    use iced::{Point, widget::shader::Program};

    #[test]
    fn remote_cursor_tracks_mouse_hotspot_and_stops_at_desktop_edges() {
        let mut surface = Surface {
            id: 4,
            size: [1600, 900],
            frame: Arc::default(),
            cursor: Cursor::rgba([24, 32], [4, 8], &[255; 24 * 32 * 4]),
            #[cfg(feature = "test-desktop")]
            test_cursor: false,
        };
        // Half-scale tile with a nonzero origin in the workspace.
        let bounds = Rectangle::new(Point::new(224., 80.), iced::Size::new(800., 450.));
        let pos = mouse::Cursor::Available(Point::new(424., 180.));
        assert_eq!(
            surface.mouse_interaction(&(), bounds, pos),
            mouse::Interaction::Hidden
        );
        let rect = surface.draw(&(), pos, bounds).cursor_rect.unwrap();
        assert_eq!(rect, [196. / 800., 92. / 450., 24. / 800., 32. / 450.]);
        let corner = mouse::Cursor::Available(Point::new(225., 81.));
        let rect = surface.draw(&(), corner, bounds).cursor_rect.unwrap();
        assert!(rect[0] < 0. && rect[1] < 0.); // clip the image, never shift the click
        for away in [
            mouse::Cursor::Unavailable,
            mouse::Cursor::Available(Point::new(223., 180.)),
        ] {
            assert!(surface.draw(&(), away, bounds).cursor_rect.is_none());
            assert_eq!(
                surface.mouse_interaction(&(), bounds, away),
                mouse::Interaction::None
            );
        }
        surface.cursor = Cursor::Default;
        assert!(surface.draw(&(), pos, bounds).cursor_rect.is_none());
        assert_eq!(
            surface.mouse_interaction(&(), bounds, pos),
            mouse::Interaction::Idle
        );
    }

    #[test]
    fn reject_malformed_pointer_shapes_and_recognize_a_null_cursor() {
        for cursor in [
            Cursor::rgba([0, 0], [0, 0], &[]),
            Cursor::rgba([32, 32], [0, 0], &[0; 16]),
            Cursor::rgba([1, 1], [1, 0], &[255; 4]),
            Cursor::rgba([1, 1], [0, 1], &[255; 4]),
            Cursor::rgba([u32::MAX, u32::MAX], [0, 0], &[]),
        ] {
            assert!(matches!(cursor, Cursor::Default));
        }
        assert!(matches!(
            Cursor::rgba([1, 1], [0, 0], &[255, 255, 255, 0]),
            Cursor::Hidden
        ));
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;
    #[test]
    fn throttled_patches_merge_and_schedule_the_last_upload() {
        let now = Instant::now();
        let mut frame = Frame::default();
        frame.pace(10, now);
        frame.packed([3, 3], [0, 0, 3, 3], vec![0; 9]).unwrap();
        assert_eq!(frame.upload(now, true), Some([0, 0, 3, 3]));
        let early = now + Duration::from_millis(10);
        let due = now + Duration::from_millis(100);
        frame.packed([3, 3], [0, 0, 1, 1], vec![1]).unwrap();
        frame.packed([3, 3], [2, 2, 1, 1], vec![2]).unwrap();
        assert_eq!(frame.pace(10, early), Some(due));
        assert_eq!(frame.upload(early, false), None);
        assert_eq!(frame.upload(due, false), Some([0, 0, 3, 3]));
        assert_eq!(frame.pixels[0], 1u32.to_le());
        assert_eq!(frame.pixels[8], 2u32.to_le());
        assert_eq!(frame.pace(10, due), None);
        assert_eq!(frame.presented, 2);
    }

    #[test]
    fn continuous_updates_respect_display_rate() {
        for fps in [1, 10, 24, 60, 90, 120] {
            let mut f = Frame::default();
            let start = Instant::now();
            f.pace(fps, start);
            for i in 0..1000 {
                f.packed([1, 1], [0, 0, 1, 1], vec![i]).unwrap();
                f.upload(start + Duration::from_millis(i.into()), false);
            }
            assert_eq!(f.presented, u64::from(fps));
        }
    }
    #[test]
    fn samples_only_changed_pixels_and_resets_counters_on_reconnect() {
        let mut frame = Frame::default();
        let now = Instant::now();
        frame.sample(now, (100, 100));
        frame.packed([2, 2], [0, 0, 2, 2], vec![1; 4]).unwrap();
        frame.packed([2, 2], [0, 0, 1, 1], vec![2]).unwrap();
        frame.presented = 1;
        frame.sample(now + Duration::from_secs(1), (2_500_100, 125_100));
        assert_eq!(frame.mbps, Some((20., 1.)));
        assert_eq!(frame.rates, Some((1., 20.)));
        frame.sample(now + Duration::from_secs(2), (2_500_100, 125_100));
        assert_eq!(frame.mbps, Some((0., 0.)));
        assert_eq!(frame.rates, Some((0., 0.)));
        frame.microphone_failed = true;
        frame.reconnect(1);
        assert!(!frame.microphone_failed);
        assert_eq!(frame.mbps, None);

        assert_eq!(frame.rates, None);
        assert_eq!(frame.size, [0, 0]);
        frame.packed([2, 2], [0, 0, 2, 2], vec![0; 4]).unwrap();
        assert_eq!(frame.retry, 0);
    }
    #[test]
    fn hidden_damage_is_current_and_only_native_frames_may_discard_the_copy() {
        let mut frame = Frame::default();
        let now = Instant::now();
        let pixels = vec![1, 2, 3, 4];
        let original = pixels.as_ptr();
        frame.packed([2, 2], [0, 0, 2, 2], pixels).unwrap();
        assert_eq!(original, frame.pixels.as_ptr());
        let at = frame.visibility(false, now).unwrap();
        assert!(!frame.visible());
        assert_eq!(frame.native_transition(now), None);
        frame.packed([2, 2], [1, 1, 1, 1], vec![9]).unwrap();
        assert_eq!(frame.pixels, [1, 2, 3, 9]);
        assert!(frame.expired(at));
        assert_eq!(frame.native_transition(at), Some(true));
        assert!(frame.pixels.is_empty() && frame.dirty.is_none());
        frame
            .patch([2, 2], [0, 0, 1, 1], |_, _| panic!("hidden update"))
            .unwrap();
        frame.visibility(true, at);
        assert_eq!(frame.native_transition(at), Some(false));
        frame
            .patch([2, 2], [0, 0, 2, 2], |_, data| data.fill(100))
            .unwrap();
        assert_eq!(frame.pixels(), &[100; 16]);
    }
    #[test]
    fn late_updates_cannot_resurrect_a_retired_desktop() {
        let mut frame = Frame::default();
        frame
            .packed([1280, 720], [0, 0, 1280, 720], vec![42; 1280 * 720])
            .unwrap();
        frame.retire();
        frame.packed([1, 1], [0, 0, 1, 1], vec![42]).unwrap();
        assert_eq!(frame.size, [0, 0]);
        assert_eq!(frame.pixels.capacity(), 0);
        assert!(frame.dirty.is_none() && frame.cursor.is_none() && frame.expired(Instant::now()));
    }
}
