//! One instanced pipeline draws everything: solid rects, alpha-mask glyphs and
//! color glyphs, all as textured quads in painter's order.

use crate::text::{ATLAS_SIZE, Upload};
use bytemuck::{Pod, Zeroable};

pub const MODE_SOLID: u32 = 0;
pub const MODE_MASK: u32 = 1;
pub const MODE_COLOR: u32 = 2;
/// Solid rect with corners rounded by `radius` pixels.
pub const MODE_ROUNDED: u32 = 3;
/// Circular stroke: center in `uv0` (quad-local pixels; set `uv1` equal),
/// radius in `radius`, stroke width in `extra`. The quad clips the arc.
pub const MODE_RING: u32 = 4;
/// Soft shadow of a rounded rect inset by `extra` (the blur) on every side.
pub const MODE_SHADOW: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Quad {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub uv0: [f32; 2],
    pub uv1: [f32; 2],
    pub color: [f32; 4],
    pub mode: u32,
    pub radius: f32,
    pub extra: f32,
    /// Corner radius of `clip`.
    pub clip_r: f32,
    /// Only draw inside this rounded rect (x, y, w, h); w = 0 means no clip.
    pub clip: [f32; 4],
}

impl Quad {
    pub fn rect(x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) -> Self {
        Self {
            pos: [x, y],
            size: [w, h],
            uv0: [0.0; 2],
            uv1: [0.0; 2],
            color,
            mode: MODE_SOLID,
            radius: 0.0,
            extra: 0.0,
            clip_r: 0.0,
            clip: [0.0; 4],
        }
    }

    pub fn rounded(x: f32, y: f32, w: f32, h: f32, radius: f32, color: [f32; 4]) -> Self {
        Self {
            mode: MODE_ROUNDED,
            radius,
            ..Self::rect(x, y, w, h, color)
        }
    }

    /// Quarter (or partial) circle stroke; the quad bounds select the part.
    #[allow(clippy::too_many_arguments)]
    pub fn ring(
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        center: [f32; 2],
        radius: f32,
        width: f32,
        color: [f32; 4],
    ) -> Self {
        Self {
            mode: MODE_RING,
            uv0: center,
            uv1: center,
            radius,
            extra: width,
            ..Self::rect(x, y, w, h, color)
        }
    }

    /// Shadow for the rounded rect `x, y, w, h`, spread by `blur`.
    pub fn shadow(x: f32, y: f32, w: f32, h: f32, radius: f32, blur: f32, color: [f32; 4]) -> Self {
        Self {
            mode: MODE_SHADOW,
            radius,
            extra: blur,
            ..Self::rect(x - blur, y - blur, w + 2.0 * blur, h + 2.0 * blur, color)
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    size: [f32; 2],
    linear_out: u32,
    _pad: u32,
}

const SHADER: &str = r"
struct Globals { size: vec2<f32>, linear_out: u32, _pad: u32 };
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct In {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) uv0: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) mode: u32,
    @location(6) radius: f32,
    @location(7) extra: f32,
    @location(8) clip_r: f32,
    @location(9) clip: vec4<f32>,
};
struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) mode: u32,
    @location(3) local: vec2<f32>,
    @location(4) @interpolate(flat) shape: vec4<f32>,
    @location(5) @interpolate(flat) clip: vec4<f32>,
    @location(6) @interpolate(flat) clip_r: f32,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32, i: In) -> Out {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0));
    let c = corners[vi];
    let p = i.pos + c * i.size;
    var o: Out;
    o.pos = vec4(p.x / g.size.x * 2.0 - 1.0, 1.0 - p.y / g.size.y * 2.0, 0.0, 1.0);
    o.uv = mix(i.uv0, i.uv1, c);
    o.color = i.color;
    o.mode = i.mode;
    o.local = c * i.size;
    o.shape = vec4(i.size, i.radius, i.extra);
    o.clip = i.clip;
    o.clip_r = i.clip_r;
    return o;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(0.04045));
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    var c = i.color;
    if (i.mode == 1u) {
        c = vec4(c.rgb, c.a * textureSampleLevel(atlas, samp, i.uv, 0.0).a);
    } else if (i.mode == 2u) {
        let t = textureSampleLevel(atlas, samp, i.uv, 0.0);
        c = vec4(t.rgb, t.a * c.a);
    } else if (i.mode == 3u) {
        let half = i.shape.xy * 0.5;
        let r = min(i.shape.z, min(half.x, half.y));
        let q = abs(i.local - half) - (half - vec2(r));
        let d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
        c = vec4(c.rgb, c.a * clamp(0.5 - d, 0.0, 1.0));
    } else if (i.mode == 4u) {
        let d = abs(length(i.local - i.uv) - i.shape.z) - i.shape.w * 0.5;
        c = vec4(c.rgb, c.a * clamp(0.5 - d, 0.0, 1.0));
    } else if (i.mode == 5u) {
        let blur = max(i.shape.w, 0.5);
        let half = i.shape.xy * 0.5 - vec2(blur);
        let r = min(i.shape.z, min(half.x, half.y));
        let q = abs(i.local - i.shape.xy * 0.5) - (half - vec2(r));
        let d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
        let a = 1.0 - smoothstep(-blur, blur, d);
        c = vec4(c.rgb, c.a * a * a);
    }
    if (i.clip.z > 0.0) {
        let half = i.clip.zw * 0.5;
        let r = min(i.clip_r, min(half.x, half.y));
        let q = abs(i.pos.xy - i.clip.xy - half) - (half - vec2(r));
        let d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
        c = vec4(c.rgb, c.a * clamp(0.5 - d, 0.0, 1.0));
    }
    if (g.linear_out == 1u) {
        c = vec4(to_linear(c.rgb), c.a);
    }
    return c;
}
";

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    atlas: wgpu::Texture,
    instances: wgpu::Buffer,
    capacity: usize,
}

impl Gpu {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("quads"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glyph atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let atlas_view = atlas.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("quads"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("quads"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("quads"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![
            0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2,
            4 => Float32x4, 5 => Uint32, 6 => Float32,
            7 => Float32, 8 => Float32, 9 => Float32x4
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("quads"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Quad>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attrs,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let capacity = 16 * 1024;
        let instances = Self::instance_buffer(&device, capacity);
        Self {
            device,
            queue,
            format,
            pipeline,
            bind_group,
            globals,
            atlas,
            instances,
            capacity,
        }
    }

    fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("quads"),
            size: (capacity * std::mem::size_of::<Quad>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn upload(&self, uploads: &[Upload]) {
        for u in uploads {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: u.x,
                        y: u.y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &u.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(u.w * 4),
                    rows_per_image: Some(u.h),
                },
                wgpu::Extent3d {
                    width: u.w,
                    height: u.h,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    pub fn draw(
        &mut self,
        view: &wgpu::TextureView,
        size: (u32, u32),
        quads: &[Quad],
        clear: [f32; 4],
    ) {
        if quads.len() > self.capacity {
            self.capacity = quads.len().next_power_of_two();
            self.instances = Self::instance_buffer(&self.device, self.capacity);
        }
        self.queue
            .write_buffer(&self.instances, 0, bytemuck::cast_slice(quads));
        let linear_out = u32::from(self.format.remove_srgb_suffix() != self.format);
        self.queue.write_buffer(
            &self.globals,
            0,
            bytemuck::bytes_of(&Globals {
                size: [size.0 as f32, size.1 as f32],
                linear_out,
                _pad: 0,
            }),
        );
        let clear = if linear_out == 1 {
            clear.map(|c| srgb_to_linear(c) as f64)
        } else {
            clear.map(f64::from)
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear[0],
                            g: clear[1],
                            b: clear[2],
                            a: clear[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if !quads.is_empty() {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, self.instances.slice(..));
                pass.draw(0..6, 0..quads.len() as u32);
            }
        }
        self.queue.submit([encoder.finish()]);
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}
