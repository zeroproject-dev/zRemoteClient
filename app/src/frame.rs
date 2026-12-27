//! Native window outline and matching alpha mask for the four corners.
use crate::{Job, Message};
use iced::{
    Element, Fill, Rectangle, mouse, wgpu,
    widget::{Shader, column, row, shader, space, stack},
    window,
};

pub const WINDOW_RADIUS: f32 = 12.;

#[derive(Clone, Copy, Default)]
pub struct Info {
    pub maximized: bool,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub native_id: isize,
}

/// Synchronize with the actual window, including OS-triggered maximize/restore.
pub fn sync(id: window::Id, fullscreen: bool) -> Job {
    #[cfg(windows)]
    return window::run(id, move |w| {
        use window::raw_window_handle::RawWindowHandle;
        let Ok(handle) = w.window_handle() else {
            return Info::default();
        };
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return Info::default();
        };
        Info {
            native_id: h.hwnd.get(),
            maximized: win::apply(h.hwnd.get() as _, fullscreen),
        }
    })
    .map(Message::Maximized);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let _ = fullscreen;
        window::is_maximized(id).then(move |maximized| {
            window::run(id, move |w| {
                use window::raw_window_handle::RawWindowHandle;
                let native_id = match w.window_handle().ok().map(|h| h.as_raw()) {
                    #[cfg(target_os = "macos")]
                    Some(RawWindowHandle::AppKit(h)) => {
                        use objc2::MainThreadMarker;
                        use objc2_app_kit::NSView;
                        if MainThreadMarker::new().is_some() {
                            // SAFETY: the view is valid only inside this window callback.
                            // Store its window number, never the borrowed Objective-C pointer.
                            unsafe { h.ns_view.cast::<NSView>().as_ref() }
                                .window()
                                .map_or(0, |window| window.windowNumber())
                        } else {
                            0
                        }
                    }
                    #[cfg(target_os = "linux")]
                    Some(RawWindowHandle::Xlib(h)) => h.window as isize,
                    #[cfg(target_os = "linux")]
                    Some(RawWindowHandle::Xcb(h)) => h.window.get() as isize,
                    _ => 0,
                };
                Info {
                    maximized,
                    native_id,
                }
            })
            .map(Message::Maximized)
        })
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = fullscreen;
        window::is_maximized(id).map(|maximized| Message::Maximized(Info { maximized }))
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{
            CreateRectRgn, CreateRoundRectRgn, DeleteObject, EqualRgn, GetWindowRgn, SetWindowRgn,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowRect, HWND_NOTOPMOST,
                HWND_TOPMOST, ICON_BIG, IsIconic, IsZoomed, LoadIconW, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOOWNERZORDER, SWP_NOSIZE, SendMessageW, SetWindowPos, WM_GETICON, WM_SETICON,
                WS_EX_TOPMOST,
            },
        },
    };

    // Called on the Iced event thread with the borrowed window handle. Windows
    // takes ownership only when SetWindowRgn succeeds. Avoid reapplying an
    // identical region as that can trigger another window size notification.
    pub(super) fn apply(hwnd: HWND, fullscreen: bool) -> bool {
        unsafe {
            // Iced sets only ICON_SMALL. Use the shared application resource
            // for the taskbar and Alt+Tab, with its lifetime owned by Windows.
            if SendMessageW(hwnd, WM_GETICON, ICON_BIG as usize, 0) == 0 {
                let module = GetModuleHandleW(std::ptr::null());
                let icon = LoadIconW(module, std::ptr::without_provenance(1));
                if !icon.is_null() {
                    SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icon as isize);
                }
            }
            let maximized = IsZoomed(hwnd) != 0;
            // Cover secondary taskbars only while we own the foreground.
            // Never hide Explorer's taskbars or affect other windows.
            let cover = fullscreen && GetForegroundWindow() == hwnd && IsIconic(hwnd) == 0;
            let topmost = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            if cover != topmost {
                SetWindowPos(
                    hwnd,
                    if cover { HWND_TOPMOST } else { HWND_NOTOPMOST },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
            let mut rect = RECT::default();
            if IsIconic(hwnd) != 0 || GetWindowRect(hwnd, &mut rect) == 0 {
                return maximized;
            }
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            if width <= 0 || height <= 0 {
                return maximized;
            }
            let old = CreateRectRgn(0, 0, 0, 0);
            if old.is_null() {
                return maximized;
            }
            let exists = GetWindowRgn(hwnd, old) != 0;
            if fullscreen || maximized {
                if exists {
                    SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
                }
            } else {
                let scale = GetDpiForWindow(hwnd) as f32 / 96.;
                let diameter = (super::WINDOW_RADIUS * 2. * scale).round() as i32;
                let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
                if !region.is_null()
                    && ((exists && EqualRgn(old, region) != 0)
                        || SetWindowRgn(hwnd, region, 1) == 0)
                {
                    DeleteObject(region);
                }
            }
            DeleteObject(old);
            maximized
        }
    }
}

// Only four 12 × 12 logical pixel quads are shaded. The rest of the frame,
// including the remote texture, stays in its original render pass.
pub fn rounded(body: Element<'_, Message>) -> Element<'_, Message> {
    let corner = |i| {
        Shader::new(Corner(i))
            .width(WINDOW_RADIUS)
            .height(WINDOW_RADIUS)
    };
    let corners = column![
        row![corner(0), space().width(Fill), corner(1)],
        space().height(Fill),
        row![corner(2), space().width(Fill), corner(3)]
    ];
    stack![body, corners].into()
}

#[derive(Debug, Clone, Copy)]
struct Corner(u32);
struct Mask(wgpu::RenderPipeline);
impl shader::Program<Message> for Corner {
    type State = ();
    type Primitive = Self;
    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Self {
        *self
    }
}
impl shader::Primitive for Corner {
    type Pipeline = Mask;
    fn prepare(
        &self,
        _: &mut Mask,
        _: &wgpu::Device,
        _: &wgpu::Queue,
        _: &Rectangle,
        _: &shader::Viewport,
    ) {
    }
    fn draw(&self, p: &Mask, pass: &mut wgpu::RenderPass<'_>) -> bool {
        pass.set_pipeline(&p.0);
        pass.draw(0..3, self.0..self.0 + 1);
        true
    }
}
impl shader::Pipeline for Mask {
    fn new(d: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        use wgpu::*;
        let module = d.create_shader_module(include_wgsl!("corner.wgsl"));
        let fade = BlendComponent {
            src_factor: BlendFactor::Zero,
            dst_factor: BlendFactor::SrcAlpha,
            operation: BlendOperation::Add,
        };
        Self(d.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Window corners"),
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
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState {
                        color: fade,
                        alpha: fade,
                    }),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview: None,
            cache: None,
        }))
    }
}
