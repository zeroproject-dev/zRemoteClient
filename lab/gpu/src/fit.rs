//! Local scale control for a fixed-size desktop. All coordinates are physical pixels.
use super::{FMT, read_pixel};
use anyhow::{Result, ensure};
use serde_json::json;
use wgpu::*;

#[derive(Clone, Copy, Debug)]
struct Fit {
    src: [u32; 2],
    origin: [u32; 2],
    size: [u32; 2],
}

impl Fit {
    fn new(src: [u32; 2], window: [u32; 2]) -> Option<Self> {
        if src.contains(&0) || window.contains(&0) {
            return None;
        }
        let [sw, sh] = src.map(u64::from);
        let [w, h] = window.map(u64::from);
        let [width, height] = if w * sh <= h * sw {
            [w, (w * sh / sw).max(1)]
        } else {
            [(h * sw / sh).max(1), h]
        };
        Some(Self {
            src,
            origin: [((w - width) / 2) as u32, ((h - height) / 2) as u32],
            size: [width as u32, height as u32],
        })
    }

    fn pointer(&self, at: [u32; 2]) -> Option<[u32; 2]> {
        let coord = |i: usize| {
            let v = at[i].checked_sub(self.origin[i])?;
            if v >= self.size[i] {
                return None;
            }
            // Texture sample at the pixel center, including when downscaling.
            let value =
                (u128::from(v) * 2 + 1) * u128::from(self.src[i]) / (2 * u128::from(self.size[i]));
            Some(value as u32)
        };
        Some([coord(0)?, coord(1)?])
    }
}

fn marker([x, y]: [u32; 2]) -> [u8; 4] {
    [x as u8, y as u8, (x >> 8) as u8, (y >> 8) as u8]
}

pub(super) fn check(d: &Device, q: &Queue) -> Result<()> {
    let shader = d.create_shader_module(include_wgsl!("fit.wgsl"));
    let pipeline = d.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("local scale"),
        layout: None,
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            targets: &[Some(FMT.into())],
            compilation_options: Default::default(),
        }),
        multiview: None,
        cache: None,
    });
    let texture = |[width, height]: [u32; 2], usage| {
        d.create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: FMT,
            usage,
            view_formats: &[],
        })
    };
    let desktop = [800, 600];
    let src = texture(
        desktop,
        TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
    );
    let pixels: Vec<u8> = (0..600)
        .flat_map(|y| (0..800).flat_map(move |x| marker([x, y])))
        .collect();
    q.write_texture(
        src.as_image_copy(),
        &pixels,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(800 * 4),
            rows_per_image: None,
        },
        src.size(),
    );
    let group = d.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[BindGroupEntry {
            binding: 0,
            resource: BindingResource::TextureView(&src.create_view(&Default::default())),
        }],
    });
    for window @ [w, h] in [
        [1920, 1080],
        [1200, 1920],
        [1365, 768],
        [640, 480],
        [800, 600],
    ] {
        let fit = Fit::new(desktop, window).unwrap();
        let [x, y] = fit.origin;
        let [a, b] = fit.size;
        let out = texture(
            window,
            TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT,
        );
        let view = out.create_view(&Default::default());
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_viewport(x as f32, y as f32, a as f32, b as f32, 0., 1.);
            pass.draw(0..3, 0..1);
        }
        q.submit([enc.finish()]);
        let mut points = vec![
            [0, 0],
            [w - 1, h - 1],
            [x, y],
            [x + a - 1, y + b - 1],
            [x + a / 2, y + b / 2],
            [x + a - 1, y],
            [x, y + b - 1],
        ];
        if x > 0 {
            points.extend([[x - 1, h / 2], [x + a, h / 2]])
        }
        if y > 0 {
            points.extend([[w / 2, y - 1], [w / 2, y + b]])
        }
        points.sort_unstable();
        points.dedup();
        for &at in &points {
            let actual = read_pixel(d, q, &out, at[0], at[1])?;
            let expected = fit.pointer(at).map(marker).unwrap_or([0, 0, 0, 255]);
            ensure!(
                actual == expected,
                "{window:?} at {at:?}: {actual:?} != {expected:?}"
            );
        }
        println!(
            "{}",
            json!({"desktop":desktop,"window":window,"offset":fit.origin,"viewport":fit.size,"pixels_checked":points.len(),"ok":true})
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bars_and_corners() {
        let fit = Fit::new([800, 600], [1920, 1080]).unwrap();
        assert_eq!(fit.origin, [240, 0]);
        assert_eq!(fit.size, [1440, 1080]);
        assert_eq!(fit.pointer([239, 540]), None);
        assert_eq!(fit.pointer([1680, 540]), None);
        assert_eq!(fit.pointer([240, 0]), Some([0, 0]));
        assert_eq!(fit.pointer([1679, 1079]), Some([799, 599]));
        assert_eq!(fit.pointer([960, 540]), Some([400, 300]));
    }
    #[test]
    fn odd_window_and_minimized() {
        assert!(Fit::new([800, 600], [0, 0]).is_none());
        let fit = Fit::new([800, 600], [1365, 768]).unwrap();
        assert_eq!(fit.origin, [170, 0]);
        assert_eq!(fit.pointer([1194, 500]), None);
        assert_eq!(fit.pointer([0, 500]), None);
    }
}
