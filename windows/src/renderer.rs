use crate::geometry::PhysicalImageTransform;
use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;
use std::collections::HashMap;

pub const IMAGE_SHADER_WGSL: &str = r#"
struct TileUniforms {
    origin_phys: vec2<f32>,
    tile_size: vec2<f32>,
    stage_bounds_phys: vec4<f32>,
    phys_scale: f32,
    top_corner_radius_phys: f32,
    nearest: u32,
    _pad0: u32,
};

@group(0) @binding(0) var<uniform> u: TileUniforms;
@group(1) @binding(0) var t_image: texture_2d<f32>;
@group(1) @binding(1) var s_linear: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    // Fullscreen triangle covering clip space (-1..1).
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(@builtin(position) frag_pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src_px = (frag_pos.xy - u.origin_phys) / u.phys_scale;
    if (src_px.x < 0.0 || src_px.y < 0.0 || src_px.x >= u.tile_size.x || src_px.y >= u.tile_size.y) {
        discard;
    }

    // Clip only the upper-left and upper-right rounded corners of the stage (matching CSS
    // `.viewer-content { border-radius: 5px 5px 0 0; overflow: hidden; }`). Bottom corners
    // remain sharp 90° and all pixels outside the two top-corner arcs stay untouched.
    var corner_alpha = 1.0;
    let r = u.top_corner_radius_phys;
    if (r > 0.0 && frag_pos.y < u.stage_bounds_phys.y + r) {
        if (frag_pos.x < u.stage_bounds_phys.x + r) {
            let d = length(frag_pos.xy - vec2<f32>(u.stage_bounds_phys.x + r, u.stage_bounds_phys.y + r)) - r;
            corner_alpha = clamp(0.5 - d, 0.0, 1.0);
        } else if (frag_pos.x > u.stage_bounds_phys.z - r) {
            let d = length(frag_pos.xy - vec2<f32>(u.stage_bounds_phys.z - r, u.stage_bounds_phys.y + r)) - r;
            corner_alpha = clamp(0.5 - d, 0.0, 1.0);
        }
        if (corner_alpha <= 0.0) {
            discard;
        }
    }

    var color: vec4<f32>;
    if (u.nearest != 0u) {
        let coord = clamp(
            vec2<i32>(floor(src_px)),
            vec2<i32>(0, 0),
            vec2<i32>(u.tile_size) - vec2<i32>(1, 1),
        );
        color = textureLoad(t_image, coord, 0);
    } else {
        let uv = src_px / u.tile_size;
        color = textureSampleLevel(t_image, s_linear, uv, 0.0);
    }
    return vec4<f32>(color.rgb, color.a * corner_alpha);
}
"#;

pub const BLUR_SHADER_WGSL: &str = r#"
struct BlurUniforms {
    dst_rect: vec4<f32>,
    step_uv: vec2<f32>,
    sigma_taps: f32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> b: BlurUniforms;
@group(1) @binding(0) var t_src: texture_2d<f32>;
@group(1) @binding(1) var s_linear: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(@builtin(position) frag_pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = clamp((frag_pos.xy - b.dst_rect.xy) / b.dst_rect.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    if (b.sigma_taps <= 0.001) {
        let sampled = textureSampleLevel(t_src, s_linear, uv, 0.0);
        return vec4<f32>(sampled.rgb, 1.0);
    }
    var acc = vec4<f32>(0.0);
    var weight_sum = 0.0;
    let inv_two_sigma_sq = 0.5 / (b.sigma_taps * b.sigma_taps);
    for (var i: i32 = -8; i <= 8; i = i + 1) {
        let fi = f32(i);
        let w = exp(-(fi * fi) * inv_two_sigma_sq);
        let sample_uv = clamp(uv + b.step_uv * fi, vec2<f32>(0.0), vec2<f32>(1.0));
        acc = acc + textureSampleLevel(t_src, s_linear, sample_uv, 0.0) * w;
        weight_sum = weight_sum + w;
    }
    return vec4<f32>((acc / weight_sum).rgb, 1.0);
}
"#;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct TileUniforms {
    origin_phys: [f32; 2],
    tile_size: [f32; 2],
    stage_bounds_phys: [f32; 4],
    phys_scale: f32,
    top_corner_radius_phys: f32,
    nearest: u32,
    _pad0: u32,
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurUniforms {
    dst_rect: [f32; 4],
    step_uv: [f32; 2],
    sigma_taps: f32,
    _pad: f32,
}

struct GpuTile {
    offset_x: u32,
    offset_y: u32,
    width: u32,
    height: u32,
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

/// Resident GPU texture budget (1 GiB): comfortably keeps up to 20 × 4K screenshots (~633 MiB)
/// or 20 × 1440p screenshots (~281 MiB) permanently resident in VRAM for zero-hitch 180 Hz
/// switching, while evicting inactive LRU textures if a session loads extreme 8K/64 MP images.
pub const GPU_TEXTURE_BUDGET_BYTES: u64 = 1024 * 1024 * 1024;

/// Computes which unpinned image IDs to evict (oldest `last_used` first) so resident GPU
/// texture memory stays within `budget_bytes`. Active/pinned images are never evicted.
pub fn select_gpu_eviction_ids(
    entries: &[(String, u64, u64)],
    pinned_ids: &[&str],
    budget_bytes: u64,
) -> Vec<String> {
    let mut total_bytes: u64 = entries.iter().map(|(_, bytes, _)| *bytes).sum();
    if total_bytes <= budget_bytes {
        return Vec::new();
    }
    let mut candidates: Vec<(&str, u64, u64)> = entries
        .iter()
        .filter(|(id, _, _)| !pinned_ids.contains(&id.as_str()))
        .map(|(id, bytes, last_used)| (id.as_str(), *bytes, *last_used))
        .collect();
    candidates.sort_by_key(|&(_, _, last_used)| last_used);

    let mut evicted = Vec::new();
    for (id, bytes, _) in candidates {
        if total_bytes <= budget_bytes {
            break;
        }
        total_bytes = total_bytes.saturating_sub(bytes);
        evicted.push(id.to_string());
    }
    evicted
}

struct GpuImage {
    width: u32,
    height: u32,
    tiles: Vec<GpuTile>,
    byte_size: u64,
    last_used: u64,
}

struct UniformSlot {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// Half-resolution full-UI backdrop blur targets and auxiliary `egui_wgpu::Renderer`.
/// Allocated lazily ONLY while a modal is open and dropped immediately when the modal closes
/// (0 bytes VRAM and 0 CPU/GPU overhead during normal comparison viewing).
struct BlurResources {
    size: [u32; 2],
    _tex_a: wgpu::Texture,
    view_a: wgpu::TextureView,
    tex_a_bg: wgpu::BindGroup,
    _tex_b: wgpu::Texture,
    view_b: wgpu::TextureView,
    tex_b_bg: wgpu::BindGroup,
    h_uniform: UniformSlot,
    v_uniform: UniformSlot,
    blit_uniform: UniformSlot,
    egui_renderer: egui_wgpu::Renderer,
    font_size: [usize; 2],
    font_gen: u64,
}

impl BlurResources {
    fn create_target(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        texture_bgl: &wgpu::BindGroupLayout,
        linear_sampler: &wgpu::Sampler,
        size: [u32; 2],
        label: &str,
    ) -> (wgpu::Texture, wgpu::TextureView, wgpu::BindGroup) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: texture_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(linear_sampler),
                },
            ],
        });
        (tex, view, bg)
    }

    fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        uniform_bgl: &wgpu::BindGroupLayout,
        texture_bgl: &wgpu::BindGroupLayout,
        linear_sampler: &wgpu::Sampler,
        size: [u32; 2],
    ) -> Self {
        let make_uniform = |label: &str| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<BlurUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: uniform_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            UniformSlot { buffer, bind_group }
        };

        let (tex_a, view_a, tex_a_bg) = Self::create_target(
            device,
            format,
            texture_bgl,
            linear_sampler,
            size,
            "modal-backdrop-blur-a",
        );
        let (tex_b, view_b, tex_b_bg) = Self::create_target(
            device,
            format,
            texture_bgl,
            linear_sampler,
            size,
            "modal-backdrop-blur-b",
        );

        Self {
            size,
            _tex_a: tex_a,
            view_a,
            tex_a_bg,
            _tex_b: tex_b,
            view_b,
            tex_b_bg,
            h_uniform: make_uniform("blur-h-uniform"),
            v_uniform: make_uniform("blur-v-uniform"),
            blit_uniform: make_uniform("blur-blit-uniform"),
            egui_renderer: egui_wgpu::Renderer::new(
                device,
                format,
                egui_wgpu::RendererOptions::default(),
            ),
            font_size: [0, 0],
            font_gen: 0,
        }
    }

    fn resize(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        texture_bgl: &wgpu::BindGroupLayout,
        linear_sampler: &wgpu::Sampler,
        size: [u32; 2],
    ) {
        if self.size == size {
            return;
        }
        let (tex_a, view_a, tex_a_bg) = Self::create_target(
            device,
            format,
            texture_bgl,
            linear_sampler,
            size,
            "modal-backdrop-blur-a",
        );
        let (tex_b, view_b, tex_b_bg) = Self::create_target(
            device,
            format,
            texture_bgl,
            linear_sampler,
            size,
            "modal-backdrop-blur-b",
        );
        self.size = size;
        self._tex_a = tex_a;
        self.view_a = view_a;
        self.tex_a_bg = tex_a_bg;
        self._tex_b = tex_b;
        self.view_b = view_b;
        self.tex_b_bg = tex_b_bg;
    }
}

pub struct GpuImageStore {
    pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    uniform_bgl: wgpu::BindGroupLayout,
    texture_bgl: wgpu::BindGroupLayout,
    linear_sampler: wgpu::Sampler,
    target_format: wgpu::TextureFormat,
    texture_format: wgpu::TextureFormat,
    max_texture_dim: u32,
    images: HashMap<String, GpuImage>,
    access_clock: u64,
    uniform_pool: Vec<UniformSlot>,
    prepared_draws: Vec<PreparedDraw>,
    blur_resources: Option<BlurResources>,
    prepared_blur_blit: Option<[u32; 4]>,
    screen_size_px: [u32; 2],
}

struct PreparedDraw {
    image_id: String,
    tile_index: usize,
    uniform_slot: usize,
    scissor: [u32; 4],
}

impl GpuImageStore {
    pub fn init(render_state: &egui_wgpu::RenderState) {
        let device = &render_state.device;
        let target_format = render_state.target_format;
        let texture_format = if target_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let max_texture_dim = device.limits().max_texture_dimension_2d.max(2048);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("upscale-compare-image-shader"),
            source: wgpu::ShaderSource::Wgsl(IMAGE_SHADER_WGSL.into()),
        });

        let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("upscale-compare-blur-shader"),
            source: wgpu::ShaderSource::Wgsl(BLUR_SHADER_WGSL.into()),
        });

        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image-uniform-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image-texture-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("image-pipeline-layout"),
            bind_group_layouts: &[&uniform_bgl, &texture_bgl],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("image-render-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendState::ALPHA_BLENDING.color,
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let blur_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("modal-backdrop-blur-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &blur_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &blur_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("image-linear-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let store = Self {
            pipeline,
            blur_pipeline,
            uniform_bgl,
            texture_bgl,
            linear_sampler,
            target_format,
            texture_format,
            max_texture_dim,
            images: HashMap::new(),
            access_clock: 0,
            uniform_pool: Vec::new(),
            prepared_draws: Vec::new(),
            blur_resources: None,
            prepared_blur_blit: None,
            screen_size_px: [1, 1],
        };

        render_state
            .renderer
            .write()
            .callback_resources
            .insert(store);
    }

    /// Uploads decoded RGBA8 bytes directly to GPU texture memory (with automatic tiling
    /// only if the image exceeds the adapter's max_texture_dimension_2d).
    /// Callers immediately drop the CPU `Vec<u8>` right after this returns.
    pub fn upload_image(
        render_state: &egui_wgpu::RenderState,
        id: &str,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) {
        let device = &render_state.device;
        let queue = &render_state.queue;
        let mut renderer = render_state.renderer.write();
        let Some(store) = renderer.callback_resources.get_mut::<GpuImageStore>() else {
            return;
        };

        let max_dim = store.max_texture_dim;
        let full_stride = width * 4;
        let mut tiles = Vec::new();

        let mut offset_y = 0u32;
        while offset_y < height {
            let tile_h = (height - offset_y).min(max_dim);
            let mut offset_x = 0u32;
            while offset_x < width {
                let tile_w = (width - offset_x).min(max_dim);
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("comparison-source-tile"),
                    size: wgpu::Extent3d {
                        width: tile_w,
                        height: tile_h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: store.texture_format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });

                let start_byte =
                    (offset_y as usize * full_stride as usize) + (offset_x as usize * 4);
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &rgba[start_byte..],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(full_stride),
                        rows_per_image: None,
                    },
                    wgpu::Extent3d {
                        width: tile_w,
                        height: tile_h,
                        depth_or_array_layers: 1,
                    },
                );

                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("comparison-tile-bg"),
                    layout: &store.texture_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&store.linear_sampler),
                        },
                    ],
                });

                tiles.push(GpuTile {
                    offset_x,
                    offset_y,
                    width: tile_w,
                    height: tile_h,
                    _texture: texture,
                    bind_group,
                });

                offset_x += tile_w;
            }
            offset_y += tile_h;
        }

        store.access_clock = store.access_clock.wrapping_add(1);
        let byte_size = (width as u64) * (height as u64) * 4;
        store.images.insert(
            id.to_string(),
            GpuImage {
                width,
                height,
                tiles,
                byte_size,
                last_used: store.access_clock,
            },
        );
    }

    pub fn has_image(render_state: &egui_wgpu::RenderState, id: &str) -> bool {
        let renderer = render_state.renderer.read();
        renderer
            .callback_resources
            .get::<GpuImageStore>()
            .is_some_and(|store| store.images.contains_key(id))
    }

    /// Returns `true` only if `id` is resident on the GPU AND its uploaded pixel dimensions
    /// match `(width, height)`, preventing stale or mismatched textures from ever being reused.
    pub fn has_image_matching(
        render_state: &egui_wgpu::RenderState,
        id: &str,
        width: u32,
        height: u32,
    ) -> bool {
        let renderer = render_state.renderer.read();
        renderer
            .callback_resources
            .get::<GpuImageStore>()
            .and_then(|store| store.images.get(id))
            .is_some_and(|img| img.width == width && img.height == height)
    }

    /// Returns a snapshot of all image IDs currently resident in GPU memory.
    pub fn all_image_ids(render_state: &egui_wgpu::RenderState) -> Vec<String> {
        let renderer = render_state.renderer.read();
        renderer
            .callback_resources
            .get::<GpuImageStore>()
            .map(|store| store.images.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Marks `pinned_ids` (typically the currently displayed A/B images) as most recently used
    /// and evicts inactive GPU textures only if total resident texture VRAM exceeds the budget.
    pub fn touch_and_enforce_budget(render_state: &egui_wgpu::RenderState, pinned_ids: &[String]) {
        let mut renderer = render_state.renderer.write();
        let Some(store) = renderer.callback_resources.get_mut::<GpuImageStore>() else {
            return;
        };
        for id in pinned_ids {
            if let Some(img) = store.images.get_mut(id) {
                store.access_clock = store.access_clock.wrapping_add(1);
                img.last_used = store.access_clock;
            }
        }
        let entries: Vec<(String, u64, u64)> = store
            .images
            .iter()
            .map(|(id, img)| (id.clone(), img.byte_size, img.last_used))
            .collect();
        let pinned_refs: Vec<&str> = pinned_ids.iter().map(String::as_str).collect();
        for evict_id in select_gpu_eviction_ids(&entries, &pinned_refs, GPU_TEXTURE_BUDGET_BYTES) {
            store.images.remove(&evict_id);
        }
    }

    pub fn remove_image(render_state: &egui_wgpu::RenderState, id: &str) {
        let mut renderer = render_state.renderer.write();
        if let Some(store) = renderer.callback_resources.get_mut::<GpuImageStore>() {
            store.images.remove(id);
        }
    }

    pub fn retain_images(render_state: &egui_wgpu::RenderState, keep_ids: &[String]) {
        let mut renderer = render_state.renderer.write();
        if let Some(store) = renderer.callback_resources.get_mut::<GpuImageStore>() {
            store.images.retain(|id, _| keep_ids.contains(id));
            if keep_ids.is_empty() {
                store.blur_resources = None;
                store.prepared_blur_blit = None;
            }
        }
    }

    /// Returns `true` when the auxiliary modal-backdrop renderer needs the latest egui font atlas
    /// uploaded (on first modal open, after font atlas resize, or after UI text/DPI changes).
    pub fn needs_backdrop_font_sync(
        render_state: &egui_wgpu::RenderState,
        font_size: [usize; 2],
        font_gen: u64,
    ) -> bool {
        let renderer = render_state.renderer.read();
        let Some(store) = renderer.callback_resources.get::<GpuImageStore>() else {
            return true;
        };
        store
            .blur_resources
            .as_ref()
            .is_none_or(|b| b.font_size != font_size || b.font_gen != font_gen)
    }

    /// Immediately drops temporary modal-backdrop blur textures and auxiliary egui renderer so
    /// 0 bytes of blur VRAM remain once all modals are closed.
    pub fn release_backdrop_blur(render_state: &egui_wgpu::RenderState) {
        let mut renderer = render_state.renderer.write();
        if let Some(store) = renderer.callback_resources.get_mut::<GpuImageStore>() {
            store.blur_resources = None;
            store.prepared_blur_blit = None;
        }
    }

    fn ensure_uniform_slot(
        uniform_pool: &mut Vec<UniformSlot>,
        uniform_bgl: &wgpu::BindGroupLayout,
        device: &wgpu::Device,
        index: usize,
    ) {
        while uniform_pool.len() <= index {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tile-uniform-buffer"),
                size: std::mem::size_of::<TileUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tile-uniform-bg"),
                layout: uniform_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            uniform_pool.push(UniformSlot { buffer, bind_group });
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WgpuPresentationConfig {
    pub label: &'static str,
    pub backends: wgpu::Backends,
    pub dx12_swapchain_kind: wgpu::wgt::Dx12SwapchainKind,
    pub transparent_backbuffer: bool,
    pub present_mode: wgpu::PresentMode,
    pub desired_maximum_frame_latency: Option<u32>,
}

/// Returns an ordered list of wgpu startup configurations from most optimal to safest fallback.
///
/// On Windows, `wgpu` prefers Vulkan ahead of DX12 when both are enabled, and Vulkan + FIFO
/// (`PresentMode::AutoVsync`) hits severe semaphore-wait pacing stalls (`gfx-rs/wgpu#8310`,
/// `#8354`) on NVIDIA Windows drivers that drop high-refresh-rate monitors (e.g. 180 Hz) well
/// below native refresh and stall Win32's modal window-move loop.
///
/// On Windows 11 with high-refresh displays and NVIDIA GPUs that advertise hardware Multi-Plane
/// Overlays (MPO), an opaque DX12 `CreateSwapChainForHwnd` (`DXGI_ALPHA_MODE_IGNORE`) swapchain
/// gets promoted by DWM onto a hardware overlay plane (`Hardware Composed: Independent Flip`).
/// Window state transitions (minimize/maximize/close) or even desktop occlusion changes from
/// OTHER applications trigger MPO plane handoffs that can flash solid/tinted green or briefly
/// drop the window for 1–few frames.
///
/// Presenting DX12 through DirectComposition (`Dx12SwapchainKind::DxgiFromVisual`) with a
/// premultiplied-alpha swapchain (`transparent_backbuffer: true` → `DXGI_ALPHA_MODE_PREMULTIPLIED`,
/// while rendering strictly opaque pixels with `alpha = 1.0`) keeps Windows 11 DWM in stable GPU
/// composition (`Composed: Flip`) instead of hardware MPO promotion, while `PresentMode::Mailbox`
/// + `desired_maximum_frame_latency = Some(2)` preserves:
/// - True triple buffering (`swap_chain_buffer = maximum_frame_latency + 1 = 3` in `wgpu-hal`),
///   preventing `WaitForSingleObject(waitable)` stalls during 180 Hz high-polling-rate panning
/// - Tear-free 180 Hz+ DWM composition with non-blocking `Present(0, 0)` latest-frame discard
/// - Zero idle CPU/GPU usage under `eframe`'s reactive event loop
///
/// If DirectComposition or DX12 Mailbox fails on an unusual driver, VM, or Wine setup,
/// subsequent entries safely fall back to DX12 HWND `AutoVsync` and then Vulkan/OpenGL
/// `AutoVsync` instead of aborting startup.
pub fn build_wgpu_presentation_fallbacks_with_dx12(
    is_windows: bool,
    env_backends: Option<wgpu::Backends>,
    env_dx12_swapchain: Option<wgpu::wgt::Dx12SwapchainKind>,
) -> Vec<WgpuPresentationConfig> {
    if let Some(backends) = env_backends {
        let is_win_dx12 = is_windows && backends == wgpu::Backends::DX12;
        let dx12_swapchain_kind = if is_win_dx12 {
            env_dx12_swapchain.unwrap_or(wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual)
        } else {
            env_dx12_swapchain.unwrap_or(wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd)
        };
        let transparent_backbuffer =
            is_win_dx12 && dx12_swapchain_kind == wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual;
        let present_mode = if is_win_dx12 {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        };
        let latency = if is_win_dx12 { Some(2) } else { Some(1) };
        let mut candidates = vec![WgpuPresentationConfig {
            label: "WGPU_BACKEND override",
            backends,
            dx12_swapchain_kind,
            transparent_backbuffer,
            present_mode,
            desired_maximum_frame_latency: latency,
        }];
        let safe_backends = wgpu::Backends::PRIMARY | wgpu::Backends::GL;
        if backends != safe_backends
            || present_mode != wgpu::PresentMode::AutoVsync
            || transparent_backbuffer
        {
            candidates.push(WgpuPresentationConfig {
                label: "Safe multi-backend fallback (AutoVsync, latency=2)",
                backends: safe_backends,
                dx12_swapchain_kind: wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd,
                transparent_backbuffer: false,
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: Some(2),
            });
        }
        return candidates;
    }

    if is_windows {
        let primary_dx12_kind =
            env_dx12_swapchain.unwrap_or(wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual);
        let primary_transparent = primary_dx12_kind == wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual;
        let primary_label = if primary_transparent {
            "DX12 (DirectComposition, Mailbox, triple-buffered)"
        } else {
            "DX12 (HWND override, Mailbox, triple-buffered)"
        };
        vec![
            WgpuPresentationConfig {
                label: primary_label,
                backends: wgpu::Backends::DX12,
                dx12_swapchain_kind: primary_dx12_kind,
                transparent_backbuffer: primary_transparent,
                present_mode: wgpu::PresentMode::Mailbox,
                desired_maximum_frame_latency: Some(2),
            },
            WgpuPresentationConfig {
                label: "DX12 fallback (HWND, AutoVsync, latency=2)",
                backends: wgpu::Backends::DX12,
                dx12_swapchain_kind: wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd,
                transparent_backbuffer: false,
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: Some(2),
            },
            WgpuPresentationConfig {
                label: "Vulkan/GL fallback (AutoVsync, latency=2)",
                backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
                dx12_swapchain_kind: wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd,
                transparent_backbuffer: false,
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: Some(2),
            },
        ]
    } else {
        vec![
            WgpuPresentationConfig {
                label: "Vulkan (AutoVsync, latency=2)",
                backends: wgpu::Backends::VULKAN,
                dx12_swapchain_kind: wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd,
                transparent_backbuffer: false,
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: Some(2),
            },
            WgpuPresentationConfig {
                label: "OpenGL/GLES fallback (AutoVsync, latency=2)",
                backends: wgpu::Backends::GL,
                dx12_swapchain_kind: wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd,
                transparent_backbuffer: false,
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: Some(2),
            },
            WgpuPresentationConfig {
                label: "Vulkan/GL fallback (AutoVsync, latency=1)",
                backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
                dx12_swapchain_kind: wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd,
                transparent_backbuffer: false,
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: Some(1),
            },
        ]
    }
}

/// Convenience wrapper without an explicit `WGPU_DX12_PRESENTATION_SYSTEM` override.
pub fn build_wgpu_presentation_fallbacks(
    is_windows: bool,
    env_backends: Option<wgpu::Backends>,
) -> Vec<WgpuPresentationConfig> {
    build_wgpu_presentation_fallbacks_with_dx12(is_windows, env_backends, None)
}

/// Selects the primary (preferred) wgpu backend and swapchain presentation parameters.
pub fn select_wgpu_presentation_config(
    is_windows: bool,
    env_backends: Option<wgpu::Backends>,
) -> WgpuPresentationConfig {
    build_wgpu_presentation_fallbacks(is_windows, env_backends)[0]
}

fn root_clear_color(target_format: wgpu::TextureFormat) -> wgpu::Color {
    let conv = |v: u8| -> f64 {
        let s = v as f64 / 255.0;
        if target_format.is_srgb() {
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        } else {
            s
        }
    };
    wgpu::Color {
        r: conv(0x10),
        g: conv(0x11),
        b: conv(0x14),
        a: 1.0,
    }
}

#[derive(Clone)]
pub struct ImageLayerDraw {
    pub image_id: String,
    pub expected_size: [u32; 2],
    pub transform: PhysicalImageTransform,
    /// Clip rectangle in logical egui points.
    pub clip_rect: egui::Rect,
}

/// Pure 1:1 physical-pixel comparison image renderer used during normal (non-modal) viewing.
pub struct ComparisonPaintCallback {
    pub layers: Vec<ImageLayerDraw>,
    pub stage_rect: egui::Rect,
    pub top_corner_radius: f32,
}

impl CallbackTrait for ComparisonPaintCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen_descriptor: &ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(store) = callback_resources.get_mut::<GpuImageStore>() else {
            return Vec::new();
        };

        let screen_w = screen_descriptor.size_in_pixels[0];
        let screen_h = screen_descriptor.size_in_pixels[1];
        let ppp = screen_descriptor.pixels_per_point as f64;
        store.screen_size_px = [screen_w, screen_h];
        store.prepared_draws.clear();
        store.prepared_blur_blit = None;
        store.blur_resources = None;

        let stage_bounds_phys = [
            (self.stage_rect.min.x as f64 * ppp) as f32,
            (self.stage_rect.min.y as f64 * ppp) as f32,
            (self.stage_rect.max.x as f64 * ppp) as f32,
            (self.stage_rect.max.y as f64 * ppp) as f32,
        ];
        let top_corner_radius_phys = (self.top_corner_radius as f64 * ppp) as f32;

        let GpuImageStore {
            uniform_bgl,
            images,
            uniform_pool,
            prepared_draws,
            ..
        } = store;

        let mut slot_index = 0usize;

        for layer in &self.layers {
            let sx0 = ((layer.clip_rect.min.x as f64 * ppp).round().max(0.0) as u32).min(screen_w);
            let sy0 = ((layer.clip_rect.min.y as f64 * ppp).round().max(0.0) as u32).min(screen_h);
            let sx1 = ((layer.clip_rect.max.x as f64 * ppp).round().max(0.0) as u32).min(screen_w);
            let sy1 = ((layer.clip_rect.max.y as f64 * ppp).round().max(0.0) as u32).min(screen_h);
            if sx1 <= sx0 || sy1 <= sy0 {
                continue;
            }
            let scissor = [sx0, sy0, sx1 - sx0, sy1 - sy0];

            let Some(img) = images.get(&layer.image_id) else {
                continue;
            };
            if img.width != layer.expected_size[0] || img.height != layer.expected_size[1] {
                continue;
            }

            for (tile_index, tile) in img.tiles.iter().enumerate() {
                let tile_origin_x = layer.transform.origin_phys.x
                    + tile.offset_x as f64 * layer.transform.phys_scale;
                let tile_origin_y = layer.transform.origin_phys.y
                    + tile.offset_y as f64 * layer.transform.phys_scale;
                let tile_end_x = tile_origin_x + tile.width as f64 * layer.transform.phys_scale;
                let tile_end_y = tile_origin_y + tile.height as f64 * layer.transform.phys_scale;

                // Frustum cull tiles outside the scissor rect.
                if tile_end_x <= sx0 as f64
                    || tile_origin_x >= sx1 as f64
                    || tile_end_y <= sy0 as f64
                    || tile_origin_y >= sy1 as f64
                {
                    continue;
                }

                GpuImageStore::ensure_uniform_slot(uniform_pool, uniform_bgl, device, slot_index);
                let uniforms = TileUniforms {
                    origin_phys: [tile_origin_x as f32, tile_origin_y as f32],
                    tile_size: [tile.width as f32, tile.height as f32],
                    stage_bounds_phys,
                    phys_scale: layer.transform.phys_scale as f32,
                    top_corner_radius_phys,
                    nearest: u32::from(layer.transform.nearest),
                    _pad0: 0,
                };
                queue.write_buffer(
                    &uniform_pool[slot_index].buffer,
                    0,
                    bytemuck::bytes_of(&uniforms),
                );
                prepared_draws.push(PreparedDraw {
                    image_id: layer.image_id.clone(),
                    tile_index,
                    uniform_slot: slot_index,
                    scissor,
                });
                slot_index += 1;
            }
        }

        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(store) = callback_resources.get::<GpuImageStore>() else {
            return;
        };

        if store.prepared_draws.is_empty() {
            return;
        }

        render_pass.set_pipeline(&store.pipeline);
        render_pass.set_viewport(
            0.0,
            0.0,
            store.screen_size_px[0] as f32,
            store.screen_size_px[1] as f32,
            0.0,
            1.0,
        );

        for draw in &store.prepared_draws {
            let Some(gpu_img) = store.images.get(&draw.image_id) else {
                continue;
            };
            let Some(tile) = gpu_img.tiles.get(draw.tile_index) else {
                continue;
            };
            render_pass.set_scissor_rect(
                draw.scissor[0],
                draw.scissor[1],
                draw.scissor[2],
                draw.scissor[3],
            );
            render_pass.set_bind_group(0, &store.uniform_pool[draw.uniform_slot].bind_group, &[]);
            render_pass.set_bind_group(1, &tile.bind_group, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }
}

/// Zero-sized marker callback inserted into `CentralPanel` while a modal is open so the
/// drained background primitive stream can be split at the exact Z-order where the GPU
/// comparison images sit (above stage background/seam, below split divider/badges/toolbar).
pub struct BackdropStageSlot;

struct BackdropTileDraw {
    uniform_bg: wgpu::BindGroup,
    tile_bg: wgpu::BindGroup,
    scissor: [u32; 4],
}

struct BackdropStageDrawCallback {
    pipeline: wgpu::RenderPipeline,
    draws: Vec<BackdropTileDraw>,
    off_size: [u32; 2],
}

impl CallbackTrait for BackdropStageDrawCallback {
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        _callback_resources: &CallbackResources,
    ) {
        render_pass.set_pipeline(&self.pipeline);
        render_pass.set_viewport(
            0.0,
            0.0,
            self.off_size[0] as f32,
            self.off_size[1] as f32,
            0.0,
            1.0,
        );
        for draw in &self.draws {
            render_pass.set_scissor_rect(
                draw.scissor[0],
                draw.scissor[1],
                draw.scissor[2],
                draw.scissor[3],
            );
            render_pass.set_bind_group(0, &draw.uniform_bg, &[]);
            render_pass.set_bind_group(1, &draw.tile_bg, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }
}

/// Renders the ENTIRE background interface (top bar, comparison images, split divider line &
/// handle, A/B corner pills, floating zoom toolbar, bottom image bar, or landing screen) into
/// a half-resolution offscreen target, blurs it via a 2-pass 17-tap separable Gaussian shader
/// matching CSS `backdrop-filter: blur(5px)`, and blits it seamlessly behind the open modal.
pub struct FullUiBackdropBlurCallback {
    pub before_stage: Vec<egui::epaint::ClippedPrimitive>,
    pub stage_layers: Vec<ImageLayerDraw>,
    pub stage_rect: egui::Rect,
    pub top_corner_radius: f32,
    pub after_stage: Vec<egui::epaint::ClippedPrimitive>,
    pub font_image: Option<egui::ColorImage>,
    pub font_gen: u64,
}

impl CallbackTrait for FullUiBackdropBlurCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen_descriptor: &ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(store) = callback_resources.get_mut::<GpuImageStore>() else {
            return Vec::new();
        };

        let screen_w = screen_descriptor.size_in_pixels[0];
        let screen_h = screen_descriptor.size_in_pixels[1];
        if screen_w == 0 || screen_h == 0 {
            store.prepared_blur_blit = None;
            return Vec::new();
        }
        let ppp = screen_descriptor.pixels_per_point as f64;
        store.screen_size_px = [screen_w, screen_h];
        store.prepared_draws.clear();
        store.prepared_blur_blit = None;

        // Half-resolution offscreen target preserves thin 1px UI lines/borders/text smoothly
        // while keeping GPU fillrate and transient VRAM low.
        let half_scale = 0.5f64;
        let off_w = ((screen_w as f64 * half_scale).ceil() as u32).max(1);
        let off_h = ((screen_h as f64 * half_scale).ceil() as u32).max(1);

        let stage_bounds_half = [
            (self.stage_rect.min.x as f64 * ppp * half_scale) as f32,
            (self.stage_rect.min.y as f64 * ppp * half_scale) as f32,
            (self.stage_rect.max.x as f64 * ppp * half_scale) as f32,
            (self.stage_rect.max.y as f64 * ppp * half_scale) as f32,
        ];
        let top_corner_radius_half = (self.top_corner_radius as f64 * ppp * half_scale) as f32;

        match store.blur_resources.as_mut() {
            Some(blur) => {
                blur.resize(
                    device,
                    store.target_format,
                    &store.texture_bgl,
                    &store.linear_sampler,
                    [off_w, off_h],
                );
            }
            None => {
                store.blur_resources = Some(BlurResources::new(
                    device,
                    store.target_format,
                    &store.uniform_bgl,
                    &store.texture_bgl,
                    &store.linear_sampler,
                    [off_w, off_h],
                ));
            }
        }

        let GpuImageStore {
            pipeline,
            blur_pipeline,
            uniform_bgl,
            images,
            uniform_pool,
            blur_resources,
            target_format,
            ..
        } = store;

        let Some(blur) = blur_resources.as_mut() else {
            return Vec::new();
        };

        // Sync egui's font atlas to the auxiliary renderer only when newly created or changed.
        if let Some(font_image) = &self.font_image {
            let font_size = font_image.size;
            let delta = egui::epaint::ImageDelta::full(
                egui::ImageData::from(font_image.clone()),
                egui::TextureOptions::LINEAR,
            );
            blur.egui_renderer
                .update_texture(device, queue, egui::TextureId::default(), &delta);
            blur.font_size = font_size;
            blur.font_gen = self.font_gen;
        }

        // Prepare half-resolution comparison image tile draws in exact alignment with off_desc.
        let mut slot_index = 0usize;
        let mut backdrop_tile_draws = Vec::new();
        for layer in &self.stage_layers {
            let hx0 = ((layer.clip_rect.min.x as f64 * ppp * half_scale)
                .floor()
                .max(0.0) as u32)
                .min(off_w);
            let hy0 = ((layer.clip_rect.min.y as f64 * ppp * half_scale)
                .floor()
                .max(0.0) as u32)
                .min(off_h);
            let hx1 = ((layer.clip_rect.max.x as f64 * ppp * half_scale)
                .ceil()
                .max(0.0) as u32)
                .min(off_w);
            let hy1 = ((layer.clip_rect.max.y as f64 * ppp * half_scale)
                .ceil()
                .max(0.0) as u32)
                .min(off_h);
            if hx1 <= hx0 || hy1 <= hy0 {
                continue;
            }
            let scissor = [hx0, hy0, hx1 - hx0, hy1 - hy0];

            let Some(img) = images.get(&layer.image_id) else {
                continue;
            };
            if img.width != layer.expected_size[0] || img.height != layer.expected_size[1] {
                continue;
            }

            for tile in &img.tiles {
                let tile_origin_x = (layer.transform.origin_phys.x
                    + tile.offset_x as f64 * layer.transform.phys_scale)
                    * half_scale;
                let tile_origin_y = (layer.transform.origin_phys.y
                    + tile.offset_y as f64 * layer.transform.phys_scale)
                    * half_scale;
                let phys_scale_h = layer.transform.phys_scale * half_scale;
                let tile_end_x = tile_origin_x + tile.width as f64 * phys_scale_h;
                let tile_end_y = tile_origin_y + tile.height as f64 * phys_scale_h;

                if tile_end_x <= hx0 as f64
                    || tile_origin_x >= hx1 as f64
                    || tile_end_y <= hy0 as f64
                    || tile_origin_y >= hy1 as f64
                {
                    continue;
                }

                GpuImageStore::ensure_uniform_slot(uniform_pool, uniform_bgl, device, slot_index);
                let uniforms = TileUniforms {
                    origin_phys: [tile_origin_x as f32, tile_origin_y as f32],
                    tile_size: [tile.width as f32, tile.height as f32],
                    stage_bounds_phys: stage_bounds_half,
                    phys_scale: phys_scale_h as f32,
                    top_corner_radius_phys: top_corner_radius_half,
                    // Always use linear sampling when downsampling into the blur buffer.
                    nearest: 0,
                    _pad0: 0,
                };
                queue.write_buffer(
                    &uniform_pool[slot_index].buffer,
                    0,
                    bytemuck::bytes_of(&uniforms),
                );
                backdrop_tile_draws.push(BackdropTileDraw {
                    uniform_bg: uniform_pool[slot_index].bind_group.clone(),
                    tile_bg: tile.bind_group.clone(),
                    scissor,
                });
                slot_index += 1;
            }
        }

        // Build one combined primitive list preserving exact Z-order:
        // header/bottom-bar/stage-frame -> comparison images -> divider/badges/toolbar.
        let mut combined = Vec::with_capacity(self.before_stage.len() + self.after_stage.len() + 1);
        combined.extend(self.before_stage.iter().cloned());
        if !backdrop_tile_draws.is_empty() && self.stage_rect.is_positive() {
            combined.push(egui::epaint::ClippedPrimitive {
                clip_rect: self.stage_rect,
                primitive: egui::epaint::Primitive::Callback(
                    egui_wgpu::Callback::new_paint_callback(
                        self.stage_rect,
                        BackdropStageDrawCallback {
                            pipeline: pipeline.clone(),
                            draws: backdrop_tile_draws,
                            off_size: [off_w, off_h],
                        },
                    ),
                ),
            });
        }
        combined.extend(self.after_stage.iter().cloned());

        let off_desc = ScreenDescriptor {
            size_in_pixels: [off_w, off_h],
            pixels_per_point: (ppp * half_scale) as f32,
        };
        let extra_cmds =
            blur.egui_renderer
                .update_buffers(device, queue, egui_encoder, &combined, &off_desc);

        // Pass 0: render the ENTIRE background UI + comparison images into half-res `view_a`.
        {
            let rpass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("modal-backdrop-full-ui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &blur.view_a,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(root_clear_color(*target_format)),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            blur.egui_renderer
                .render(&mut rpass.forget_lifetime(), &combined, &off_desc);
        }

        // Match CSS `backdrop-filter: blur(5px)` scaled to half-res texels (17-tap separable).
        let sigma_h = (5.0 * ppp * half_scale) as f32;
        let tap_stride = (sigma_h / 2.8).max(1.0);
        let sigma_taps = (sigma_h / tap_stride).max(0.6);

        let h_uniforms = BlurUniforms {
            dst_rect: [0.0, 0.0, off_w as f32, off_h as f32],
            step_uv: [tap_stride / off_w as f32, 0.0],
            sigma_taps,
            _pad: 0.0,
        };
        let v_uniforms = BlurUniforms {
            dst_rect: [0.0, 0.0, off_w as f32, off_h as f32],
            step_uv: [0.0, tap_stride / off_h as f32],
            sigma_taps,
            _pad: 0.0,
        };
        let blit_uniforms = BlurUniforms {
            dst_rect: [
                0.0,
                0.0,
                (off_w as f64 / half_scale) as f32,
                (off_h as f64 / half_scale) as f32,
            ],
            step_uv: [0.0, 0.0],
            sigma_taps: 0.0,
            _pad: 0.0,
        };
        queue.write_buffer(&blur.h_uniform.buffer, 0, bytemuck::bytes_of(&h_uniforms));
        queue.write_buffer(&blur.v_uniform.buffer, 0, bytemuck::bytes_of(&v_uniforms));
        queue.write_buffer(
            &blur.blit_uniform.buffer,
            0,
            bytemuck::bytes_of(&blit_uniforms),
        );

        // Pass 1: horizontal Gaussian blur (`view_a` -> `view_b`).
        {
            let mut rpass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("modal-blur-horizontal-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &blur.view_b,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(blur_pipeline);
            rpass.set_viewport(0.0, 0.0, off_w as f32, off_h as f32, 0.0, 1.0);
            rpass.set_scissor_rect(0, 0, off_w, off_h);
            rpass.set_bind_group(0, &blur.h_uniform.bind_group, &[]);
            rpass.set_bind_group(1, &blur.tex_a_bg, &[]);
            rpass.draw(0..3, 0..1);
        }

        // Pass 2: vertical Gaussian blur (`view_b` -> `view_a`).
        {
            let mut rpass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("modal-blur-vertical-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &blur.view_a,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(blur_pipeline);
            rpass.set_viewport(0.0, 0.0, off_w as f32, off_h as f32, 0.0, 1.0);
            rpass.set_scissor_rect(0, 0, off_w, off_h);
            rpass.set_bind_group(0, &blur.v_uniform.bind_group, &[]);
            rpass.set_bind_group(1, &blur.tex_b_bg, &[]);
            rpass.draw(0..3, 0..1);
        }

        store.prepared_blur_blit = Some([0, 0, screen_w, screen_h]);
        extra_cmds
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(store) = callback_resources.get::<GpuImageStore>() else {
            return;
        };
        let (Some(scissor), Some(blur)) = (store.prepared_blur_blit, &store.blur_resources) else {
            return;
        };
        render_pass.set_pipeline(&store.blur_pipeline);
        render_pass.set_viewport(
            0.0,
            0.0,
            store.screen_size_px[0] as f32,
            store.screen_size_px[1] as f32,
            0.0,
            1.0,
        );
        render_pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
        render_pass.set_bind_group(0, &blur.blit_uniform.bind_group, &[]);
        render_pass.set_bind_group(1, &blur.tex_a_bg, &[]);
        render_pass.draw(0..3, 0..1);
    }
}
