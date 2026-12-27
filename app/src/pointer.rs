//! Remote pointer images are local to a session. Keep their hot spot on the
//! host mouse, independent of the desktop scaling and of remote frame arrival.
use iced::{Point, Size, wgpu::*};
use std::sync::{Arc, Weak};

pub const MAX_SIDE: u32 = 384;

#[derive(Clone, Default)]
pub enum Cursor {
    #[default]
    Default,
    Hidden,
    Bitmap(Arc<Bitmap>),
}

pub struct Bitmap {
    pub size: [u32; 2],
    pub hot: [u32; 2],
    pub pixels: Vec<u8>,
}

impl Cursor {
    pub fn rgba(size: [u32; 2], hot: [u32; 2], pixels: &[u8]) -> Self {
        let [w, h] = size;
        if w > MAX_SIDE
            || h > MAX_SIDE
            || hot[0] >= w
            || hot[1] >= h
            || pixels.len() != (w * h * 4) as usize
        {
            return Self::Default;
        }
        // Some stacks encode a null pointer as a transparent image.
        if !pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0) {
            return Self::Hidden;
        }
        Self::Bitmap(Arc::new(Bitmap {
            size,
            hot,
            pixels: pixels.to_vec(),
        }))
    }
}

impl Bitmap {
    // UV coordinates relative to the displayed rectangle (after letterboxing).
    // Do not shrink text carets to a fraction of a pixel in the mosaic.
    pub fn placement(&self, position: Point, bounds: Size) -> [f32; 4] {
        [
            (position.x - self.hot[0] as f32) / bounds.width,
            (position.y - self.hot[1] as f32) / bounds.height,
            self.size[0] as f32 / bounds.width,
            self.size[1] as f32 / bounds.height,
        ]
    }
}

pub fn pipeline(device: &Device, target: TextureFormat) -> RenderPipeline {
    let module = device.create_shader_module(include_wgsl!("pointer.wgsl"));
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("RDP pointer"),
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
                format: target,
                blend: Some(BlendState::ALPHA_BLENDING),
                write_mask: ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        multiview: None,
        cache: None,
    })
}

pub struct Sprite {
    texture: Texture,
    position: Buffer,
    bind: BindGroup,
    source: Weak<Bitmap>,
}

impl Sprite {
    fn new(
        device: &Device,
        pipeline: &RenderPipeline,
        srgb: bool,
        [width, height]: [u32; 2],
    ) -> Self {
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("RDP pointer RGBA"),
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: if srgb {
                TextureFormat::Rgba8UnormSrgb
            } else {
                TextureFormat::Rgba8Unorm
            },
            usage: TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let position = device.create_buffer(&BufferDescriptor {
            label: Some("RDP pointer position"),
            size: 16,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: position.as_entire_binding(),
                },
            ],
        });
        Self {
            texture,
            position,
            bind,
            source: Weak::new(),
        }
    }

    pub fn prepare(
        slot: &mut Option<Self>,
        device: &Device,
        queue: &Queue,
        pipeline: &RenderPipeline,
        srgb: bool,
        bitmap: &Arc<Bitmap>,
        rect: [f32; 4],
    ) {
        if slot
            .as_ref()
            .is_none_or(|s| [s.texture.width(), s.texture.height()] != bitmap.size)
        {
            *slot = Some(Self::new(device, pipeline, srgb, bitmap.size));
        }
        let sprite = slot.as_mut().unwrap();
        let source = Arc::downgrade(bitmap);
        if !sprite.source.ptr_eq(&source) {
            queue.write_texture(
                sprite.texture.as_image_copy(),
                &bitmap.pixels,
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bitmap.size[0] * 4),
                    rows_per_image: None,
                },
                sprite.texture.size(),
            );
            sprite.source = source;
        }
        queue.write_buffer(
            &sprite.position,
            0,
            rect.map(f32::to_ne_bytes).as_flattened(),
        );
    }

    pub fn draw(&self, pipeline: &RenderPipeline, pass: &mut RenderPass<'_>) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.draw(0..6, 0..1);
    }
}
