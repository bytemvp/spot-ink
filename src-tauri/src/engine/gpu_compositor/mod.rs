pub mod screenshot_io;
pub mod software;
pub mod uniforms;
pub mod vector_layer;

#[cfg_attr(target_os = "windows", allow(unused_imports))]
pub use screenshot_io::{save_and_copy_screenshot, FramePixelFormat, GpuFrame};
#[cfg_attr(target_os = "windows", allow(unused_imports))]
pub use software::SoftwareCompositor;
pub use uniforms::CompositeUniforms;
pub use vector_layer::AnnotationLayerCache;

use crate::engine::annotation::AnnotationEngine;
use crate::engine::effects::EffectState;
use crate::state::MonitorInfo;
use std::num::NonZeroU64;

#[derive(Clone, Copy)]
pub struct CompositorSceneInput<'a> {
    pub out_width: u32,
    pub out_height: u32,
    pub source_rect_local: Option<(f32, f32, f32, f32)>,
    pub use_window_frame: bool,
    pub opaque_composite: bool,
    pub engine: &'a AnnotationEngine,
    pub effects: &'a EffectState,
    pub monitor: &'a MonitorInfo,
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub struct CompositorSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub width: u32,
    pub height: u32,
}

struct GpuTextureSlot {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// Shared cross-platform 4-layer GPU compositor built on `wgpu` (Metal / Vulkan / DX12)
/// + `tiny-skia` cached vector layer.
pub struct GpuCompositor {
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    adapter: wgpu::Adapter,
    #[allow(dead_code)]
    instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipeline_bgra: wgpu::RenderPipeline,
    pipeline_rgba: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    fallback_view: wgpu::TextureView,
    live_bg: Option<GpuTextureSlot>,
    frozen_bg: Option<GpuTextureSlot>,
    snapshot_bg: Option<GpuTextureSlot>,
    window_bg: Option<GpuTextureSlot>,
    ann_tex: Option<GpuTextureSlot>,
    ann_cache: AnnotationLayerCache,
}

impl GpuCompositor {
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
            ..Default::default()
        });

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
            }))
        })
        .ok_or_else(|| "No compatible GPU adapter found for wgpu".to_string())?;

        Self::build_from_adapter(instance, adapter)
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub unsafe fn new_for_surface(
        target: wgpu::SurfaceTargetUnsafe,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<(Self, CompositorSurface), String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
            ..Default::default()
        });
        let surface = instance
            .create_surface_unsafe(target)
            .map_err(|e| format!("create_surface_unsafe failed: {}", e))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: Some(&surface),
                force_fallback_adapter: true,
            }))
        })
        .ok_or_else(|| "No compatible GPU adapter found for target surface".to_string())?;

        let comp = Self::build_from_adapter(instance, adapter)?;
        let surf = comp.configure_surface(surface, width, height, transparent)?;
        Ok((comp, surf))
    }

    fn build_from_adapter(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
    ) -> Result<Self, String> {
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("spotink-wgpu-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| format!("wgpu request_device failed: {}", e))?;

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spotink-composite-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(
                            std::mem::size_of::<CompositeUniforms>() as u64,
                        ),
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
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("spotink-linear-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spotink-composite-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("composite.wgsl").into()),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("spotink-composite-pl"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline_bgra =
            create_pipeline(&device, &pipeline_layout, &shader, wgpu::TextureFormat::Bgra8Unorm);
        let pipeline_rgba =
            create_pipeline(&device, &pipeline_layout, &shader, wgpu::TextureFormat::Rgba8Unorm);

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("spotink-composite-uniforms"),
            size: std::mem::size_of::<CompositeUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let fallback_tex = upload_new_texture(
            &device,
            &queue,
            1,
            1,
            wgpu::TextureFormat::Rgba8Unorm,
            &[0, 0, 0, 0],
            "spotink-fallback-1x1",
        );
        let fallback_view = fallback_tex.view;

        Ok(Self {
            adapter,
            instance,
            device,
            queue,
            bind_group_layout,
            sampler,
            pipeline_bgra,
            pipeline_rgba,
            uniform_buffer,
            fallback_view,
            live_bg: None,
            frozen_bg: None,
            snapshot_bg: None,
            window_bg: None,
            ann_tex: None,
            ann_cache: AnnotationLayerCache::new(),
        })
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn configure_surface(
        &self,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<CompositorSurface, String> {
        let w = width.max(1);
        let h = height.max(1);
        let caps = surface.get_capabilities(&self.adapter);
        if caps.formats.is_empty() || caps.alpha_modes.is_empty() {
            return Err("GPU surface reported no supported formats or alpha modes".to_string());
        }

        let format = if caps.formats.contains(&wgpu::TextureFormat::Bgra8Unorm) {
            wgpu::TextureFormat::Bgra8Unorm
        } else if caps.formats.contains(&wgpu::TextureFormat::Rgba8Unorm) {
            wgpu::TextureFormat::Rgba8Unorm
        } else {
            caps.formats[0]
        };

        let alpha_mode = if transparent {
            if caps
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
            {
                wgpu::CompositeAlphaMode::PreMultiplied
            } else if caps
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
            {
                wgpu::CompositeAlphaMode::PostMultiplied
            } else if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Inherit) {
                wgpu::CompositeAlphaMode::Inherit
            } else {
                return Err("GPU surface lacks transparent alpha mode".to_string());
            }
        } else if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes[0]
        };

        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes[0]
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: w,
            height: h,
            present_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&self.device, &config);

        Ok(CompositorSurface {
            surface,
            config,
            width: w,
            height: h,
        })
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub unsafe fn create_surface(
        &self,
        target: wgpu::SurfaceTargetUnsafe,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<CompositorSurface, String> {
        let surface = self
            .instance
            .create_surface_unsafe(target)
            .map_err(|e| format!("create_surface_unsafe failed: {}", e))?;
        self.configure_surface(surface, width, height, transparent)
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub fn resize_surface(&self, surface: &mut CompositorSurface, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if surface.width == w && surface.height == h {
            return;
        }
        surface.width = w;
        surface.height = h;
        surface.config.width = w;
        surface.config.height = h;
        surface.surface.configure(&self.device, &surface.config);
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub fn upload_live_frame(&mut self, frame: &GpuFrame) {
        let wgpu_fmt = frame_to_wgpu_format(frame.format);
        upload_slot(
            &self.device,
            &self.queue,
            &mut self.live_bg,
            frame.width,
            frame.height,
            wgpu_fmt,
            &frame.pixels,
            "spotink-live-bg",
        );
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub fn set_frozen_frame(&mut self, frame: Option<&GpuFrame>) {
        match frame {
            Some(f) => {
                let wgpu_fmt = frame_to_wgpu_format(f.format);
                upload_slot(
                    &self.device,
                    &self.queue,
                    &mut self.frozen_bg,
                    f.width,
                    f.height,
                    wgpu_fmt,
                    &f.pixels,
                    "spotink-frozen-bg",
                );
            }
            None => self.frozen_bg = None,
        }
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub fn set_snapshot_frame(&mut self, frame: Option<&GpuFrame>) {
        match frame {
            Some(f) => {
                let wgpu_fmt = frame_to_wgpu_format(f.format);
                upload_slot(
                    &self.device,
                    &self.queue,
                    &mut self.snapshot_bg,
                    f.width,
                    f.height,
                    wgpu_fmt,
                    &f.pixels,
                    "spotink-snapshot-bg",
                );
            }
            None => self.snapshot_bg = None,
        }
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub fn upload_window_frame(&mut self, frame: &GpuFrame) {
        let wgpu_fmt = frame_to_wgpu_format(frame.format);
        upload_slot(
            &self.device,
            &self.queue,
            &mut self.window_bg,
            frame.width,
            frame.height,
            wgpu_fmt,
            &frame.pixels,
            "spotink-window-bg",
        );
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub fn clear_window_frame(&mut self) {
        self.window_bg = None;
    }

    fn sync_annotations_to_gpu(&mut self, engine: &AnnotationEngine, mon: &MonitorInfo) -> bool {
        let mon_w = mon.width.max(1) as u32;
        let mon_h = mon.height.max(1) as u32;
        let dirty = self.ann_cache.sync(engine, mon_w, mon_h, mon.dpi_scale);
        if self.ann_cache.has_content() {
            if dirty || self.ann_tex.is_none() {
                if let Some(pixels) = self.ann_cache.pixels_rgba_premul() {
                    upload_slot(
                        &self.device,
                        &self.queue,
                        &mut self.ann_tex,
                        mon_w,
                        mon_h,
                        wgpu::TextureFormat::Rgba8Unorm,
                        pixels,
                        "spotink-annotations",
                    );
                }
            }
            true
        } else {
            false
        }
    }

    fn select_bg_view(
        &self,
        use_window_frame: bool,
        freeze_enabled: bool,
    ) -> Option<&wgpu::TextureView> {
        if use_window_frame {
            self.window_bg.as_ref().map(|s| &s.view)
        } else if freeze_enabled {
            self.frozen_bg.as_ref().map(|s| &s.view)
        } else {
            self.live_bg
                .as_ref()
                .map(|s| &s.view)
                .or_else(|| self.snapshot_bg.as_ref().map(|s| &s.view))
        }
    }

    fn encode_composite_pass(
        &mut self,
        target_view: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        input: &CompositorSceneInput<'_>,
    ) {
        let has_annotations = self.sync_annotations_to_gpu(input.engine, input.monitor);
        let bg_view = self.select_bg_view(input.use_window_frame, input.effects.freeze_enabled);
        let has_bg = bg_view.is_some();

        let uniforms = CompositeUniforms::build(
            input.out_width.max(1) as f32,
            input.out_height.max(1) as f32,
            input.source_rect_local,
            input.use_window_frame,
            input.opaque_composite,
            has_bg,
            has_annotations,
            input.effects,
            input.monitor,
        );
        self.queue
            .write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spotink-composite-bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        bg_view.unwrap_or(&self.fallback_view),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(if has_annotations {
                        self.ann_tex
                            .as_ref()
                            .map(|s| &s.view)
                            .unwrap_or(&self.fallback_view)
                    } else {
                        &self.fallback_view
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        let pipeline = match target_format {
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
                &self.pipeline_rgba
            }
            _ => &self.pipeline_bgra,
        };

        let clear = if input.opaque_composite {
            wgpu::Color {
                r: 0.05,
                g: 0.05,
                b: 0.07,
                a: 1.0,
            }
        } else {
            wgpu::Color::TRANSPARENT
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("spotink-composite-encoder"),
            });
        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("spotink-composite-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(pipeline);
            rpass.set_bind_group(0, &bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub fn render_to_surface(
        &mut self,
        surface: &CompositorSurface,
        input: &CompositorSceneInput<'_>,
    ) -> Result<(), String> {
        let frame = match surface.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                surface.surface.configure(&self.device, &surface.config);
                surface
                    .surface
                    .get_current_texture()
                    .map_err(|e| format!("Surface get_current_texture retry failed: {}", e))?
            }
            Err(e) => return Err(format!("Surface get_current_texture failed: {}", e)),
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut scene = *input;
        scene.out_width = surface.width;
        scene.out_height = surface.height;
        self.encode_composite_pass(&view, surface.config.format, &scene);
        frame.present();
        Ok(())
    }

    /// Renders an offscreen composite screenshot and reads back opaque RGBA8 pixels.
    pub fn render_screenshot_frame(
        &mut self,
        input: &CompositorSceneInput<'_>,
    ) -> Result<GpuFrame, String> {
        let out_w = input.out_width.max(1);
        let out_h = input.out_height.max(1);
        let rt_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spotink-screenshot-rt"),
            size: wgpu::Extent3d {
                width: out_w,
                height: out_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let rt_view = rt_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut scene = *input;
        scene.out_width = out_w;
        scene.out_height = out_h;
        scene.opaque_composite = true;
        self.encode_composite_pass(&rt_view, wgpu::TextureFormat::Rgba8Unorm, &scene);

        let unpadded_bytes_per_row = out_w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;

        let staging_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("spotink-screenshot-readback"),
            size: (padded_bytes_per_row as u64) * (out_h as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut copy_enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("spotink-screenshot-copy"),
            });
        copy_enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &rt_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(out_h),
                },
            },
            wgpu::Extent3d {
                width: out_w,
                height: out_h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(std::iter::once(copy_enc.finish()));

        let slice = staging_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("Readback map channel failed: {}", e))?
            .map_err(|e| format!("Readback map_async failed: {:?}", e))?;

        let mapped = slice.get_mapped_range();
        let row_bytes = unpadded_bytes_per_row as usize;
        let mut pixels = vec![0u8; row_bytes * (out_h as usize)];
        for y in 0..out_h as usize {
            let src_start = y * (padded_bytes_per_row as usize);
            let dst_start = y * row_bytes;
            pixels[dst_start..dst_start + row_bytes]
                .copy_from_slice(&mapped[src_start..src_start + row_bytes]);
            for px in pixels[dst_start..dst_start + row_bytes]
                .as_chunks_mut::<4>()
                .0
            {
                px[3] = 255;
            }
        }
        drop(mapped);
        staging_buf.unmap();

        Ok(GpuFrame {
            width: out_w,
            height: out_h,
            pixels,
            format: FramePixelFormat::Rgba8,
        })
    }
}

/// CPU fallback offscreen compositor used only if `GpuCompositor::new()` cannot find a GPU adapter.
pub fn render_screenshot_cpu_fallback(
    input: &CompositorSceneInput<'_>,
    bg_frame: Option<&GpuFrame>,
) -> GpuFrame {
    let mut sw = SoftwareCompositor::new();
    sw.render_screenshot_rgba(input, bg_frame)
}

fn frame_to_wgpu_format(fmt: FramePixelFormat) -> wgpu::TextureFormat {
    match fmt {
        FramePixelFormat::Bgra8 => wgpu::TextureFormat::Bgra8Unorm,
        FramePixelFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("spotink-composite-pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    })
}

fn upload_new_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    pixels: &[u8],
    label: &str,
) -> GpuTextureSlot {
    let w = width.max(1);
    let h = height.max(1);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let expected = (w as usize) * (h as usize) * 4;
    if pixels.len() >= expected {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &pixels[..expected],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    GpuTextureSlot {
        width: w,
        height: h,
        format,
        texture,
        view,
    }
}

#[allow(clippy::too_many_arguments)]
fn upload_slot(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slot: &mut Option<GpuTextureSlot>,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    pixels: &[u8],
    label: &str,
) {
    let w = width.max(1);
    let h = height.max(1);
    let expected = (w as usize) * (h as usize) * 4;
    if let Some(existing) = slot.as_ref() {
        if existing.width == w && existing.height == h && existing.format == format {
            if pixels.len() >= expected {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &existing.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &pixels[..expected],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 4),
                        rows_per_image: Some(h),
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
            }
            return;
        }
    }
    *slot = Some(upload_new_texture(
        device, queue, w, h, format, pixels, label,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::annotation::NormPoint;
    use crate::state::{ColorRgba, SpotlightShape, ToolKind};

    fn test_mon() -> MonitorInfo {
        MonitorInfo {
            id: 0,
            handle_raw: 1,
            name: "Test".to_string(),
            x: 0,
            y: 0,
            width: 64,
            height: 64,
            dpi_scale: 1.0,
            is_primary: true,
        }
    }

    #[test]
    fn cpu_fallback_renders_annotations_onto_opaque_background() {
        let mon = test_mon();
        let eff = EffectState::new();
        let mut eng = AnnotationEngine::new();
        eng.begin_stroke(
            ToolKind::Line,
            NormPoint::from_px(8.0, 32.0, 64.0, 64.0),
            ColorRgba {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            4.0,
        );
        eng.update_stroke(NormPoint::from_px(56.0, 32.0, 64.0, 64.0), false, 64.0, 64.0);
        eng.end_stroke(64.0, 64.0);

        let bg = GpuFrame {
            width: 64,
            height: 64,
            pixels: [0, 128, 0, 255].repeat(64 * 64), // BGRA green
            format: FramePixelFormat::Bgra8,
        };
        let frame = render_screenshot_cpu_fallback(
            &CompositorSceneInput {
                out_width: 64,
                out_height: 64,
                source_rect_local: None,
                use_window_frame: false,
                opaque_composite: true,
                engine: &eng,
                effects: &eff,
                monitor: &mon,
            },
            Some(&bg),
        );
        assert_eq!(frame.width, 64);
        assert_eq!(frame.height, 64);
        let center_idx = (32 * 64 + 32) * 4;
        assert!(frame.pixels[center_idx] > 200); // Red stroke at center
        assert_eq!(frame.pixels[center_idx + 3], 255);
    }

    #[test]
    fn gpu_offscreen_compositor_renders_backdrop_spotlight_and_annotations() {
        let Ok(mut compositor) = GpuCompositor::new() else {
            // Headless container without GPU/WARP adapter skips GPU execution gracefully.
            return;
        };
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.spotlight_enabled = true;
        eff.spotlight_shape = SpotlightShape::Circle;
        eff.spotlight_radius = 16.0;
        eff.spotlight_opacity = 0.75;
        eff.spotlight_feather = 4.0;
        eff.cursor_norm = (0.5, 0.5);

        let mut eng = AnnotationEngine::new();
        eng.begin_stroke(
            ToolKind::Line,
            NormPoint::from_px(16.0, 32.0, 64.0, 64.0),
            ColorRgba {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            4.0,
        );
        eng.update_stroke(NormPoint::from_px(48.0, 32.0, 64.0, 64.0), false, 64.0, 64.0);
        eng.end_stroke(64.0, 64.0);

        // Bright cyan BGRA background (B=220, G=200, R=40, A=255)
        let bg = GpuFrame {
            width: 64,
            height: 64,
            pixels: [220, 200, 40, 255].repeat(64 * 64),
            format: FramePixelFormat::Bgra8,
        };
        compositor.upload_live_frame(&bg);

        let out = compositor
            .render_screenshot_frame(&CompositorSceneInput {
                out_width: 64,
                out_height: 64,
                source_rect_local: None,
                use_window_frame: false,
                opaque_composite: true,
                engine: &eng,
                effects: &eff,
                monitor: &mon,
            })
            .expect("gpu offscreen screenshot");

        assert_eq!(out.width, 64);
        assert_eq!(out.height, 64);
        assert_eq!(out.format, FramePixelFormat::Rgba8);

        // Center pixel lies on the red stroke inside the spotlight
        let center_idx = (32 * 64 + 32) * 4;
        assert!(out.pixels[center_idx] > 200, "red={}", out.pixels[center_idx]);
        assert!(out.pixels[center_idx + 2] < 60);
        assert_eq!(out.pixels[center_idx + 3], 255);

        // Lit pixel inside spotlight but away from stroke (~24,24) vs dimmed corner (2,2)
        let lit_idx = (24 * 64 + 24) * 4;
        let dim_idx = (2 * 64 + 2) * 4;
        assert!(
            out.pixels[lit_idx + 2] > out.pixels[dim_idx + 2] + 80,
            "lit blue={}, dim blue={}",
            out.pixels[lit_idx + 2],
            out.pixels[dim_idx + 2]
        );
        assert_eq!(out.pixels[dim_idx + 3], 255);
    }
}
