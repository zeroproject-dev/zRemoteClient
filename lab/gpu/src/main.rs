//! Headless benchmark. No native window or RDP decoding in these timings.
mod fit;
use anyhow::{Result, ensure};
use iced_core::{Rectangle, Renderer as _};
use iced_wgpu::primitive::{self, Renderer as _};
use serde_json::json;
use std::time::Instant;
use wgpu::{CommandEncoder, Device, Queue, TextureFormat, TextureView, util::TextureBlitter};

const FMT: TextureFormat = TextureFormat::Rgba8Unorm;
#[derive(Debug)]
struct Desktop(TextureView, Device);
struct Blit(TextureBlitter);
impl primitive::Pipeline for Blit {
    fn new(d: &Device, _: &Queue, format: TextureFormat) -> Self {
        Self(TextureBlitter::new(d, format))
    }
}
impl primitive::Primitive for Desktop {
    type Pipeline = Blit;
    fn prepare(
        &self,
        _: &mut Blit,
        _: &Device,
        _: &Queue,
        _: &Rectangle,
        _: &iced_graphics::Viewport,
    ) {
    }
    fn render(&self, p: &Blit, enc: &mut CommandEncoder, target: &TextureView, _: &Rectangle<u32>) {
        p.0.copy(&self.1, enc, &self.0, target);
    }
}

type Draw<'a> = Box<dyn FnMut(&TextureView) + 'a>;
#[allow(clippy::too_many_arguments)]
fn renderer<'a>(
    name: &str,
    adapter: &wgpu::Adapter,
    d: &'a Device,
    q: &'a Queue,
    src: &TextureView,
    w: u32,
    h: u32,
    scale: f32,
) -> Draw<'a> {
    let src = src.clone();
    let width = w as f32 / scale;
    let height = h as f32 / scale;
    match name {
        "iced" => {
            let engine = iced_wgpu::Engine::new(
                adapter,
                d.clone(),
                q.clone(),
                FMT,
                None,
                iced_graphics::Shell::headless(),
            );
            let mut ui =
                iced_wgpu::Renderer::new(engine, iced_core::Font::DEFAULT, iced_core::Pixels(14.0));
            let viewport =
                iced_graphics::Viewport::with_physical_size(iced_core::Size::new(w, h), scale);
            let bounds = Rectangle::with_size(iced_core::Size::new(width, height));
            Box::new(move |target| {
                ui.reset(bounds);
                ui.draw_primitive(bounds, Desktop(src.clone(), d.clone()));
                ui.present(None, FMT, target, &viewport);
            })
        }
        "egui" => {
            let mut ui = egui_wgpu::Renderer::new(d, FMT, Default::default());
            let id = ui.register_native_texture(d, &src, wgpu::FilterMode::Nearest);
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [w, h],
                pixels_per_point: scale,
            };
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
            Box::new(move |target| {
                let mut mesh = egui::Mesh::with_texture(id);
                mesh.add_rect_with_uv(rect, uv, egui::Color32::WHITE);
                let jobs = [egui::ClippedPrimitive {
                    clip_rect: rect,
                    primitive: egui::epaint::Primitive::Mesh(mesh),
                }];
                let mut enc = d.create_command_encoder(&Default::default());
                let mut commands = ui.update_buffers(d, q, &mut enc, &jobs, &screen);
                {
                    let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: target,
                            resolve_target: None,
                            depth_slice: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    ui.render(&mut pass.forget_lifetime(), &jobs, &screen);
                }
                commands.push(enc.finish());
                q.submit(commands);
            })
        }
        "wgpu" => {
            let blit = TextureBlitter::new(d, FMT);
            Box::new(move |target| {
                let mut enc = d.create_command_encoder(&Default::default());
                blit.copy(d, &mut enc, &src, target);
                q.submit([enc.finish()]);
            })
        }
        _ => unreachable!(),
    }
}

fn read_pixel(d: &Device, q: &Queue, tex: &wgpu::Texture, x: u32, y: u32) -> Result<[u8; 4]> {
    let buf = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = d.create_command_encoder(&Default::default());
    let mut src = tex.as_image_copy();
    src.origin = wgpu::Origin3d { x, y, z: 0 };
    enc.copy_texture_to_buffer(
        src,
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    q.submit([enc.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    d.poll(wgpu::PollType::wait_indefinitely())?;
    rx.recv()??;
    let data = buf.slice(..).get_mapped_range();
    Ok(data[..4].try_into()?)
}

fn main() -> Result<()> {
    let start = Instant::now();
    let inst = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))?;
    let (d, q) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let info = adapter.get_info();
    if std::env::args().nth(1).as_deref() == Some("--fit") {
        return fit::check(&d, &q);
    }
    println!(
        "{}",
        json!({"adapter":info.name,"backend":format!("{:?}",info.backend),"device_init_ms":start.elapsed().as_millis()})
    );
    for (w, h, scale) in [
        (1920, 1080, 1.0),
        (2560, 1440, 1.25),
        (3840, 2160, 1.5),
        (1920, 1080, 2.0),
    ] {
        let create = |usage| {
            d.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FMT,
                usage,
                view_formats: &[],
            })
        };
        let tex = create(wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING);
        let output = create(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let src = tex.create_view(&Default::default());
        let dst = output.create_view(&Default::default());
        for name in ["wgpu", "iced", "egui"] {
            let init = Instant::now();
            let mut draw = renderer(name, &adapter, &d, &q, &src, w, h, scale);
            let init_ms = init.elapsed().as_secs_f64() * 1000.;
            for (cw, ch) in [(w, h), (128, 128)] {
                let mut image = vec![255; (cw * ch * 4) as usize];
                let mut samples = Vec::new();
                for n in 0..70 {
                    image[0] = if n % 2 == 0 { 255 } else { 0 };
                    let then = Instant::now();
                    q.write_texture(
                        tex.as_image_copy(),
                        &image,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(cw * 4),
                            rows_per_image: None,
                        },
                        wgpu::Extent3d {
                            width: cw,
                            height: ch,
                            depth_or_array_layers: 1,
                        },
                    );
                    draw(&dst);
                    d.poll(wgpu::PollType::wait_indefinitely())?;
                    if n >= 10 {
                        samples.push(then.elapsed().as_micros());
                    }
                }
                samples.sort_unstable();
                let pixel = read_pixel(&d, &q, &output, 0, 0)?;
                let far = read_pixel(&d, &q, &output, w - 1, h - 1)?;
                ensure!(
                    pixel == [0, 255, 255, 255] && far == [255; 4],
                    "{name} incorrect pixels: {pixel:?} {far:?}"
                );
                println!(
                    "{}",
                    json!({"renderer":name,"w":w,"h":h,"scale":scale,"upload":[cw,ch],"init_ms":init_ms,"n":samples.len(),"p50_us":samples[29],"p95_us":samples[56],"pixels_ok":true})
                );
            }
        }
    }
    Ok(())
}
