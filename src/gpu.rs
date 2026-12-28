//! Blur kernels as Metal compute passes (through wgpu).

use bytemuck::{Pod, Zeroable};
use std::f64::consts::PI;
use wgpu::util::DeviceExt;

/// Refuse outputs that would not fit in memory.
pub const MAX_PIXELS: u64 = 8000 * 8000;
/// Tap budget per submission; keeps the GPU watchdog and the desktop happy.
const SUBMIT_BUDGET: u64 = 1_500_000_000;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pattern {
    Radial = 2,
    Tangential = 3,
    Swirl = 4,
    Wave = 5,
}

/// Lengths are in pixels, angles in degrees, centers are 0..1 of the object.
#[derive(Clone, Debug)]
pub enum Blur {
    Gaussian {
        sigma: f64,
    },
    Streak {
        length: f64,
        angle: f64,
        arms: u32,
        smooth: bool,
    },
    Zoom {
        strength: f64,
        samples: u32,
        center: [f64; 2],
        smooth: bool,
    },
    Spin {
        angle: f64,
        samples: u32,
        center: [f64; 2],
        smooth: bool,
    },
    Field {
        pattern: Pattern,
        length: f64,
        angle: f64,
        samples: u32,
        center: [f64; 2],
        smooth: bool,
    },
    Lens {
        diameter: f64,
        softness: f64,
    },
    Bokeh {
        diameter: f64,
        blades: u32,
        highlights: f64,
    },
}

/// Straight-alpha RGBA8 image. `x`/`y` locate its corner relative to the
/// object it was made from.
#[derive(Clone)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub x: i32,
    pub y: i32,
    pub data: Vec<u8>,
}

#[derive(Debug)]
pub enum Error {
    TooLarge(u64, u64),
    Gpu(String),
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Params {
    org: [f32; 2],
    center: [f32; 2],
    size: [f32; 2],
    dir: [f32; 2],
    amount: f32,
    boost: f32,
    taps: i32,
    mode: i32,
    offset: [i32; 2],
    y0: u32,
    smooth: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct FftParams {
    dims: [u32; 2],
    n: u32,
    ns: u32,
    axis: u32,
    radix: u32,
    sign: f32,
    scale: f32,
    src_org: [i32; 2],
    dst_org: [i32; 2],
    lo: [i32; 2],
    hi: [i32; 2],
}

/// Transparent margin around the object, in pixels.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Pad {
    l: u32,
    t: u32,
    r: u32,
    b: u32,
}

impl Blur {
    pub fn is_noop(&self) -> bool {
        match *self {
            Blur::Gaussian { sigma } => sigma <= 0.05,
            Blur::Streak { length, .. } | Blur::Field { length, .. } => length < 1.0,
            Blur::Zoom { strength, .. } => strength <= 0.0,
            Blur::Spin { angle, .. } => angle.abs() <= 0.01,
            Blur::Lens { diameter, .. } | Blur::Bokeh { diameter, .. } => diameter < 1.0,
        }
    }

    /// Exact reach of the kernel on each side, so nothing clips and no
    /// empty pixels are computed.
    fn pad(&self, w: f64, h: f64) -> Pad {
        let even = |x: f64, y: f64| {
            let (x, y) = (x.ceil() as u32 + 2, y.ceil() as u32 + 2);
            Pad { l: x, t: y, r: x, b: y }
        };
        match *self {
            Blur::Gaussian { sigma } => even(sigma * 3.5, sigma * 3.5),
            Blur::Streak { length, angle, arms, smooth } => {
                let reach = length / 2.0 * if smooth { 3.0 } else { 1.0 };
                let (mut x, mut y) = (0f64, 0f64);
                for d in arm_dirs(angle, arms) {
                    x = x.max(d[0].abs() * reach);
                    y = y.max(d[1].abs() * reach);
                }
                even(x, y)
            }
            Blur::Zoom { strength, center, .. } => {
                let side = |v: f64| (v * strength).ceil() as u32 + 2;
                Pad {
                    l: side(center[0] * w),
                    t: side(center[1] * h),
                    r: side((1.0 - center[0]) * w),
                    b: side((1.0 - center[1]) * h),
                }
            }
            Blur::Spin { angle, center, .. } => {
                let (cx, cy) = (center[0] * w, center[1] * h);
                let half = (angle.abs() / 2.0).to_radians().min(PI);
                let (mut x0, mut y0, mut x1, mut y1) = (0f64, 0f64, w, h);
                for (px, py) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] {
                    let (dx, dy) = (px - cx, py - cy);
                    let (r, a) = (dx.hypot(dy), dy.atan2(dx));
                    let mut angles = vec![a - half, a + half];
                    // Axis crossings are the only interior extremes of an arc.
                    angles.extend(
                        (-8..=8).map(|k| k as f64 * PI / 2.0).filter(|q| (q - a).abs() <= half),
                    );
                    for t in angles {
                        x0 = x0.min(cx + r * t.cos());
                        x1 = x1.max(cx + r * t.cos());
                        y0 = y0.min(cy + r * t.sin());
                        y1 = y1.max(cy + r * t.sin());
                    }
                }
                let side = |v: f64| v.ceil() as u32 + 2;
                Pad { l: side(-x0), t: side(-y0), r: side(x1 - w), b: side(y1 - h) }
            }
            Blur::Field { length, .. } => even(length / 2.0, length / 2.0),
            Blur::Lens { diameter, .. } | Blur::Bokeh { diameter, .. } => {
                even(diameter / 2.0 + 1.0, diameter / 2.0 + 1.0)
            }
        }
    }
}

/// Unit directions, y pointing down, positive angles counter-clockwise.
fn arm_dirs(angle: f64, arms: u32) -> Vec<[f64; 2]> {
    let arms = arms.max(1);
    (0..arms)
        .map(|k| {
            let a = (angle + 180.0 * k as f64 / arms as f64).to_radians();
            // Snap so axis-aligned streaks stay exactly on the pixel grid.
            let snap = |v: f64| if v.abs() < 1e-9 { 0.0 } else { v };
            [snap(a.cos()), snap(-a.sin())]
        })
        .collect()
}

/// Factor a box of `length` px into (taps, spacing) stages. Two stages of
/// about sqrt(length) taps cover what a single pass needs `length` taps for.
fn box_stages(length: f64) -> Vec<(i32, f64)> {
    let n = length.ceil().max(1.0);
    if n <= 16.0 {
        return vec![(n as i32, length / n)];
    }
    let n1 = n.sqrt().ceil();
    let n2 = (n / n1).ceil();
    let d = length / (n1 * n2);
    vec![(n1 as i32, d), (n2 as i32, d * n1)]
}

/// Aperture weights on a (2r+1)^2 grid, normalized.
fn aperture(blur: &Blur) -> (Vec<f32>, usize) {
    let (diameter, softness, blades) = match *blur {
        Blur::Lens { diameter, softness } => (diameter, softness, 0),
        Blur::Bokeh { diameter, blades, .. } => (diameter, 0.0, blades),
        _ => unreachable!(),
    };
    let r = diameter / 2.0;
    let c = r.ceil() as i64;
    let size = (2 * c + 1) as usize;
    let falloff = (r * softness).max(1.0);
    // The first blade points up.
    let sides: Vec<(f64, f64)> = (0..blades.max(3))
        .map(|k| {
            let a = PI * (2.0 * k as f64 + 1.0) / blades.max(3) as f64 - PI / 2.0;
            (a.cos(), a.sin())
        })
        .collect();
    let apothem = r * (PI / blades.max(3) as f64).cos();
    let mut out = Vec::with_capacity(size * size);
    for y in -c..=c {
        for x in -c..=c {
            let (x, y) = (x as f64, y as f64);
            let inside = if blades < 3 {
                r - x.hypot(y)
            } else {
                sides.iter().map(|(nx, ny)| apothem - (x * nx + y * ny)).fold(f64::MAX, f64::min)
            };
            let edge = if falloff > 1.0 { inside / falloff } else { inside + 0.5 };
            out.push(edge.clamp(0.0, 1.0) as f32);
        }
    }
    let total: f64 = out.iter().map(|&v| v as f64).sum();
    if total > 0.0 {
        out.iter_mut().for_each(|v| *v = (*v as f64 / total) as f32);
    }
    (out, size)
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    blur_module: wgpu::ShaderModule,
    fft_module: wgpu::ShaderModule,
    sampler: wgpu::Sampler,
}

/// Records dispatches and submits whenever the tap budget is used up.
struct Recorder<'a> {
    gpu: &'a Gpu,
    encoder: wgpu::CommandEncoder,
    cost: u64,
}

impl Recorder<'_> {
    fn flush(&mut self) {
        let next = self.gpu.device.create_command_encoder(&Default::default());
        self.gpu.queue.submit([std::mem::replace(&mut self.encoder, next).finish()]);
        self.cost = 0;
    }

    fn dispatch(
        &mut self,
        pipeline: &wgpu::ComputePipeline,
        entries: &[wgpu::BindGroupEntry],
        groups: [u32; 2],
        cost: u64,
    ) {
        if self.cost > 0 && self.cost + cost > SUBMIT_BUDGET {
            self.flush();
        }
        self.cost += cost;
        let group = self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries,
        });
        let mut pass = self.encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(groups[0], groups[1], 1);
    }

    /// Run a full-image pass, split into row bands when it is expensive.
    fn image_pass(
        &mut self,
        pipeline: &wgpu::ComputePipeline,
        params: Params,
        size: [u32; 2],
        taps: u64,
        rest: &[wgpu::BindGroupEntry],
    ) {
        let row = size[0] as u64 * taps.max(1);
        let band =
            ((SUBMIT_BUDGET / row.max(1)).max(8) as u32 / 8 * 8).min(size[1].div_ceil(8) * 8);
        let mut y0 = 0;
        while y0 < size[1] {
            let rows = band.min(size[1] - y0);
            let uniform = self.gpu.uniform(&Params { y0, ..params });
            let mut entries = vec![entry(0, uniform.as_entire_binding())];
            entries.extend_from_slice(rest);
            self.dispatch(
                pipeline,
                &entries,
                [size[0].div_ceil(8), rows.div_ceil(8)],
                row * rows as u64,
            );
            y0 += rows;
        }
    }
}

fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

fn view(t: &wgpu::Texture) -> wgpu::TextureView {
    t.create_view(&Default::default())
}

impl Gpu {
    pub fn new() -> Result<Self, Error> {
        let err = |e: &dyn std::fmt::Display| Error::Gpu(e.to_string());
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| err(&e))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| err(&e))?;
        let blur_module = device.create_shader_module(wgpu::include_wgsl!("blur.wgsl"));
        let fft_module = device.create_shader_module(wgpu::include_wgsl!("fft.wgsl"));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Ok(Gpu { device, queue, blur_module, fft_module, sampler })
    }

    fn pipeline(&self, module: &wgpu::ShaderModule, name: &str) -> wgpu::ComputePipeline {
        self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(name),
            layout: None,
            module,
            entry_point: Some(name),
            compilation_options: Default::default(),
            cache: None,
        })
    }

    fn uniform<T: Pod>(&self, value: &T) -> wgpu::Buffer {
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(value),
            usage: wgpu::BufferUsages::UNIFORM,
        })
    }

    fn texture(&self, w: u32, h: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    pub fn blur(&self, img: &Image, blur: &Blur, dither: f64) -> Result<Image, Error> {
        if blur.is_noop() {
            return Ok(img.clone());
        }
        let pad = blur.pad(img.w as f64, img.h as f64);
        let (w64, h64) = (
            img.w as u64 + pad.l as u64 + pad.r as u64,
            img.h as u64 + pad.t as u64 + pad.b as u64,
        );
        let max_dim = self.device.limits().max_texture_dimension_2d as u64;
        if w64 * h64 > MAX_PIXELS || w64.max(h64) > max_dim {
            return Err(Error::TooLarge(w64, h64));
        }
        let (w, h) = (w64 as u32, h64 as u32);

        // Any validation or out-of-memory error surfaces here, not as a panic.
        let oom = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let invalid = self.device.push_error_scope(wgpu::ErrorFilter::Validation);

        let upload = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: img.w, height: img.h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &img.data,
        );

        let mut rec = Recorder {
            gpu: self,
            encoder: self.device.create_command_encoder(&Default::default()),
            cost: 0,
        };
        let sampler = entry(2, wgpu::BindingResource::Sampler(&self.sampler));

        // Gather and FFT passes read the tight object; separable passes need
        // the padded canvas from the start.
        let tight = !matches!(blur, Blur::Gaussian { .. } | Blur::Streak { .. });
        let (pw, ph, offset) = if tight {
            (img.w + 2, img.h + 2, [1, 1])
        } else {
            (w, h, [pad.l as i32, pad.t as i32])
        };
        let boost = match *blur {
            Blur::Bokeh { highlights, .. } => highlights as f32,
            _ => 0.0,
        };
        let input = self.texture(pw, ph);
        rec.image_pass(
            &self.pipeline(&self.blur_module, "prep"),
            Params { offset, boost, ..Default::default() },
            [pw, ph],
            1,
            &[
                entry(1, wgpu::BindingResource::TextureView(&view(&upload))),
                entry(3, wgpu::BindingResource::TextureView(&view(&input))),
            ],
        );

        // One filter pass from `src` to a new or recycled texture.
        let filter = |rec: &mut Recorder,
                      pipe: &wgpu::ComputePipeline,
                      src: &wgpu::Texture,
                      dst: &wgpu::Texture,
                      params: Params,
                      taps: u64| {
            rec.image_pass(
                pipe,
                params,
                [w, h],
                taps,
                &[
                    entry(1, wgpu::BindingResource::TextureView(&view(src))),
                    sampler.clone(),
                    entry(3, wgpu::BindingResource::TextureView(&view(dst))),
                ],
            );
        };

        // Ping-pong a list of line passes, leaving `input` untouched.
        let run_lines = |rec: &mut Recorder, passes: &[(i32, [f32; 2])]| {
            let pipe = self.pipeline(&self.blur_module, "line");
            let mut cur = self.texture(w, h);
            let mut spare = self.texture(w, h);
            for (i, &(taps, dir)) in passes.iter().enumerate() {
                let params = Params { taps, dir, ..Default::default() };
                let src = if i == 0 { &input } else { &cur };
                filter(rec, &pipe, src, &spare, params, taps as u64);
                std::mem::swap(&mut cur, &mut spare);
            }
            cur
        };
        let line_passes = |dir: [f64; 2], length: f64, boxes: usize| {
            let stages = box_stages(length);
            (0..boxes)
                .flat_map(|_| stages.clone())
                .map(|(n, s)| (n, [(dir[0] * s) as f32, (dir[1] * s) as f32]))
                .collect::<Vec<_>>()
        };

        let result = match *blur {
            Blur::Gaussian { sigma } if sigma <= 12.0 => {
                let pipe = self.pipeline(&self.blur_module, "gauss");
                let taps = (sigma * 3.5).ceil() as i32;
                let mid = self.texture(w, h);
                let out = self.texture(w, h);
                let params = Params { taps, amount: sigma as f32, ..Default::default() };
                let cost = 2 * taps as u64 + 1;
                filter(&mut rec, &pipe, &input, &mid, Params { dir: [1.0, 0.0], ..params }, cost);
                filter(&mut rec, &pipe, &mid, &out, Params { dir: [0.0, 1.0], ..params }, cost);
                out
            }
            Blur::Gaussian { sigma } => {
                // Four stacked boxes with the same variance look like a
                // gaussian, at a cost that grows with sqrt(sigma).
                let length = sigma * 3f64.sqrt();
                let mut passes = line_passes([1.0, 0.0], length, 4);
                passes.extend(line_passes([0.0, 1.0], length, 4));
                run_lines(&mut rec, &passes)
            }
            Blur::Streak { length, angle, arms, smooth } => {
                let boxes = if smooth { 3 } else { 1 };
                let dirs = arm_dirs(angle, arms);
                if dirs.len() == 1 {
                    run_lines(&mut rec, &line_passes(dirs[0], length, boxes))
                } else {
                    let pipe = self.pipeline(&self.blur_module, "accumulate");
                    // Textures start zeroed.
                    let mut acc = self.texture(w, h);
                    let mut next = self.texture(w, h);
                    for d in &dirs {
                        let arm = run_lines(&mut rec, &line_passes(*d, length, boxes));
                        rec.image_pass(
                            &pipe,
                            Params { amount: 1.0 / dirs.len() as f32, ..Default::default() },
                            [w, h],
                            2,
                            &[
                                entry(1, wgpu::BindingResource::TextureView(&view(&arm))),
                                entry(3, wgpu::BindingResource::TextureView(&view(&next))),
                                entry(4, wgpu::BindingResource::TextureView(&view(&acc))),
                            ],
                        );
                        std::mem::swap(&mut acc, &mut next);
                    }
                    acc
                }
            }
            Blur::Zoom { samples, center, smooth, .. }
            | Blur::Spin { samples, center, smooth, .. }
            | Blur::Field { samples, center, smooth, .. } => {
                let (mode, amount, dir) = match *blur {
                    Blur::Zoom { strength, .. } => (0, strength, [1.0, 0.0]),
                    Blur::Spin { angle, .. } => (1, angle.to_radians(), [1.0, 0.0]),
                    Blur::Field { pattern, length, angle, .. } => {
                        let a = angle.to_radians();
                        (pattern as i32, length, [a.cos(), a.sin()])
                    }
                    _ => unreachable!(),
                };
                let (iw, ih) = (img.w as f64, img.h as f64);
                // Long streaks need more samples than asked for, or each one
                // shows up as a separate edge. Two smooth samples would both
                // have zero weight.
                let far = |c: f64, len: f64| c.max(1.0 - c) * len;
                let radius = far(center[0], iw).hypot(far(center[1], ih));
                let streak = match *blur {
                    Blur::Zoom { strength, .. } => radius * strength,
                    Blur::Spin { angle, .. } => radius * angle.to_radians().abs(),
                    _ => amount,
                };
                let taps = samples.max(streak.min(256.0) as u32).max(3) as i32;
                let out = self.texture(w, h);
                let params = Params {
                    org: [-(pad.l as f32), -(pad.t as f32)],
                    center: [(center[0] * iw) as f32, (center[1] * ih) as f32],
                    size: [iw as f32, ih as f32],
                    dir: [dir[0] as f32, dir[1] as f32],
                    amount: amount as f32,
                    taps,
                    mode,
                    smooth: smooth as u32,
                    ..Default::default()
                };
                let pipe = self.pipeline(&self.blur_module, "gather");
                filter(&mut rec, &pipe, &input, &out, params, taps as u64);
                out
            }
            Blur::Lens { .. } | Blur::Bokeh { .. } => {
                let out = self.texture(w, h);
                self.convolve(&mut rec, &input, &out, blur, [pad.l, pad.t]);
                out
            }
        };

        // Un-premultiply, dither and pack into a buffer we can read back.
        let bytes = w64 * h64 * 4;
        let packed = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        rec.image_pass(
            &self.pipeline(&self.blur_module, "finish"),
            Params { amount: dither as f32, ..Default::default() },
            [w, h],
            1,
            &[
                entry(1, wgpu::BindingResource::TextureView(&view(&result))),
                entry(5, packed.as_entire_binding()),
            ],
        );
        rec.encoder.copy_buffer_to_buffer(&packed, 0, &readback, 0, bytes);
        rec.flush();
        for scope in [invalid, oom] {
            if let Some(e) = pollster::block_on(scope.pop()) {
                return Err(Error::Gpu(e.to_string()));
            }
        }
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| Error::Gpu(e.to_string()))?;
        let data = slice.get_mapped_range().map_err(|e| Error::Gpu(e.to_string()))?.to_vec();
        Ok(Image { w, h, x: img.x - pad.l as i32, y: img.y - pad.t as i32, data })
    }

    /// Exact aperture convolution. Images larger than one transform are cut
    /// into overlap-save tiles so memory stays bounded.
    fn convolve(
        &self,
        rec: &mut Recorder,
        src: &wgpu::Texture,
        out: &wgpu::Texture,
        blur: &Blur,
        pad: [u32; 2],
    ) {
        let (weights, size) = aperture(blur);
        let reach = (size / 2) as i32;
        let full = [out.width(), out.height()];
        // Per axis: transform length, and how many output pixels it yields.
        let plan = full.map(|len| {
            let whole = len.next_power_of_two();
            if whole <= 4096 {
                (whole, whole, 0)
            } else {
                let t = (2 * size as u32).next_power_of_two().max(4096).min(whole);
                if t == whole { (t, t, 0) } else { (t, t - 2 * reach as u32, reach) }
            }
        });
        let dims = [plan[0].0, plan[1].0];
        let count = dims[0] as usize * dims[1] as usize;

        // The aperture is centred on the origin with wrap-around.
        let mut kernel = vec![[0f32; 4]; count];
        for (i, &v) in weights.iter().enumerate() {
            let x = ((i % size) as i32 - reach).rem_euclid(dims[0] as i32) as usize;
            let y = ((i / size) as i32 - reach).rem_euclid(dims[1] as i32) as usize;
            kernel[y * dims[0] as usize + x][0] += v;
        }
        let storage = |contents: Option<&[u8]>| match contents {
            Some(contents) => self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents,
                usage: wgpu::BufferUsages::STORAGE,
            }),
            None => self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: count as u64 * 16,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
        };
        let mut spectrum = storage(Some(bytemuck::cast_slice(&kernel)));
        let mut a = storage(None);
        let mut b = storage(None);
        drop(kernel);

        let fft = self.pipeline(&self.fft_module, "fft");
        let load = self.pipeline(&self.fft_module, "load");
        let multiply = self.pipeline(&self.fft_module, "multiply");
        let store = self.pipeline(&self.fft_module, "store");
        let base = FftParams { dims, scale: 1.0 / count as f32, ..Default::default() };
        let area = [dims[0].div_ceil(8), dims[1].div_ceil(8)];
        let cost = count as u64 * 8;

        // Transforms `x` in place, using `y` as scratch.
        let transform = |rec: &mut Recorder,
                         x: &mut wgpu::Buffer,
                         y: &mut wgpu::Buffer,
                         sign: f32| {
            for axis in 0..2 {
                let n = dims[axis];
                let lines = dims[1 - axis];
                let mut ns = 1;
                while ns < n {
                    let radix = if n / ns >= 4 { 4 } else { 2 };
                    let u =
                        self.uniform(&FftParams { n, ns, axis: axis as u32, radix, sign, ..base });
                    rec.dispatch(
                        &fft,
                        &[
                            entry(0, u.as_entire_binding()),
                            entry(1, x.as_entire_binding()),
                            entry(2, y.as_entire_binding()),
                        ],
                        [(n / radix).div_ceil(8), lines.div_ceil(8)],
                        cost,
                    );
                    std::mem::swap(x, y);
                    ns *= radix;
                }
            }
        };
        transform(rec, &mut spectrum, &mut b, -1.0);

        let mut y = 0;
        while y < full[1] {
            let mut x = 0;
            while x < full[0] {
                // Tile corner in output space, then in source space
                // (the source has its own one pixel border).
                let org = [x as i32 - plan[0].2, y as i32 - plan[1].2];
                let lo = [plan[0].2, plan[1].2];
                let u = self.uniform(&FftParams {
                    src_org: [org[0] - pad[0] as i32 + 1, org[1] - pad[1] as i32 + 1],
                    dst_org: org,
                    lo,
                    hi: [lo[0] + plan[0].1 as i32, lo[1] + plan[1].1 as i32],
                    ..base
                });
                rec.dispatch(
                    &load,
                    &[
                        entry(0, u.as_entire_binding()),
                        entry(2, a.as_entire_binding()),
                        entry(3, wgpu::BindingResource::TextureView(&view(src))),
                    ],
                    area,
                    cost,
                );
                transform(rec, &mut a, &mut b, -1.0);
                rec.dispatch(
                    &multiply,
                    &[
                        entry(0, u.as_entire_binding()),
                        entry(1, a.as_entire_binding()),
                        entry(2, spectrum.as_entire_binding()),
                    ],
                    area,
                    cost,
                );
                transform(rec, &mut a, &mut b, 1.0);
                rec.dispatch(
                    &store,
                    &[
                        entry(0, u.as_entire_binding()),
                        entry(1, a.as_entire_binding()),
                        entry(4, wgpu::BindingResource::TextureView(&view(out))),
                    ],
                    area,
                    cost,
                );
                x += plan[0].1;
            }
            y += plan[1].1;
        }
    }
}

/// Crop margins too faint to see so the placed image hugs the result.
pub fn trim(img: Image) -> Image {
    let row = img.w as usize * 4;
    let visible = |px: &[u8; 4]| px[3] >= 3;
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
    for (y, line) in img.data.chunks_exact(row).enumerate() {
        if let Some(first) = line.as_chunks::<4>().0.iter().position(visible) {
            let last = line.as_chunks::<4>().0.iter().rposition(visible).unwrap();
            x0 = x0.min(first);
            x1 = x1.max(last);
            y0 = y0.min(y);
            y1 = y;
        }
    }
    if x0 == usize::MAX {
        return img;
    }
    let (x0, y0) = (x0.saturating_sub(1), y0.saturating_sub(1));
    let (x1, y1) = ((x1 + 2).min(img.w as usize), (y1 + 2).min(img.h as usize));
    let mut data = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for line in img.data[y0 * row..y1 * row].chunks_exact(row) {
        data.extend_from_slice(&line[x0 * 4..x1 * 4]);
    }
    Image {
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
        x: img.x + x0 as i32,
        y: img.y + y0 as i32,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINK: [u8; 4] = [255, 64, 192, 255];

    fn square(w: u32, h: u32) -> Image {
        Image { w, h, x: 0, y: 0, data: PINK.repeat((w * h) as usize) }
    }

    fn all_modes() -> Vec<(&'static str, Blur)> {
        let center = [0.5, 0.5];
        let field = |pattern| Blur::Field {
            pattern,
            length: 40.0,
            angle: 10.0,
            samples: 50,
            center,
            smooth: true,
        };
        vec![
            ("gaussian-small", Blur::Gaussian { sigma: 5.0 }),
            ("gaussian-large", Blur::Gaussian { sigma: 30.0 }),
            ("motion", Blur::Streak { length: 40.0, angle: 15.0, arms: 1, smooth: true }),
            ("cross", Blur::Streak { length: 40.0, angle: 0.0, arms: 4, smooth: false }),
            ("zoom", Blur::Zoom { strength: 0.5, samples: 50, center, smooth: true }),
            ("spin", Blur::Spin { angle: 45.0, samples: 50, center, smooth: true }),
            ("radial", field(Pattern::Radial)),
            ("tangential", field(Pattern::Tangential)),
            ("swirl", field(Pattern::Swirl)),
            ("wave", field(Pattern::Wave)),
            ("lens", Blur::Lens { diameter: 30.0, softness: 0.5 }),
            ("bokeh-round", Blur::Bokeh { diameter: 30.0, blades: 0, highlights: 0.0 }),
            ("bokeh-hex", Blur::Bokeh { diameter: 30.0, blades: 6, highlights: 0.0 }),
        ]
    }

    fn alpha_sum(i: &Image) -> f64 {
        i.data.as_chunks::<4>().0.iter().map(|p| p[3] as f64).sum()
    }

    /// Colour stays put (no dark fringe), nothing touches the canvas edge,
    /// and position-independent kernels keep the total coverage.
    #[test]
    fn modes_are_clean() {
        let gpu = Gpu::new().unwrap();
        let src = square(150, 90);
        for (name, blur) in all_modes() {
            let out = gpu.blur(&src, &blur, 0.0).unwrap();
            for p in out.data.as_chunks::<4>().0.iter().filter(|p| p[3] > 25) {
                for c in 0..3 {
                    assert!(p[c].abs_diff(PINK[c]) <= 3, "{name}: fringe {p:?}");
                }
            }
            let (w, h) = (out.w as usize, out.h as usize);
            for (i, p) in out.data.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i % w, i / w);
                if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                    assert!(p[3] <= 1, "{name}: clipped at {x},{y}: {}", p[3]);
                }
            }
            if !matches!(blur, Blur::Zoom { .. } | Blur::Field { .. }) {
                let ratio = alpha_sum(&out) / alpha_sum(&src);
                assert!((ratio - 1.0).abs() < 0.02, "{name}: coverage {ratio}");
            }
        }
    }

    /// The FFT path must equal the convolution written out by hand,
    /// orientation included (a triangle is not symmetric).
    #[test]
    fn fft_matches_direct_convolution() {
        let gpu = Gpu::new().unwrap();
        let mut src = square(40, 30);
        for (i, p) in src.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            p[3] = (i * 7919 % 256) as u8;
        }
        let blur = Blur::Bokeh { diameter: 15.0, blades: 3, highlights: 0.0 };
        let out = gpu.blur(&src, &blur, 0.0).unwrap();
        let (k, size) = aperture(&blur);
        let c = (size / 2) as i32;
        for y in 0..out.h as i32 {
            for x in 0..out.w as i32 {
                let mut want = 0.0;
                for ky in -c..=c {
                    for kx in -c..=c {
                        let (sx, sy) = (x + out.x - kx, y + out.y - ky);
                        if sx >= 0 && sy >= 0 && sx < 40 && sy < 30 {
                            want += src.data[((sy * 40 + sx) * 4 + 3) as usize] as f32
                                * k[((ky + c) as usize) * size + (kx + c) as usize];
                        }
                    }
                }
                let got = out.data[((y as u32 * out.w + x as u32) * 4 + 3) as usize] as f32;
                assert!((got - want).abs() <= 1.0, "{x},{y}: {got} vs {want}");
            }
        }
    }

    /// Tiled transforms must not leave seams.
    #[test]
    fn tiles_are_seamless() {
        let gpu = Gpu::new().unwrap();
        let blur = Blur::Lens { diameter: 60.0, softness: 0.5 };
        let out = gpu.blur(&square(5000, 40), &blur, 0.0).unwrap();
        assert!(out.w > 4096);
        let row = (out.h / 2 * out.w) as usize;
        let alpha = |x: usize| out.data[(row + x) * 4 + 3];
        let mid = alpha(out.w as usize / 2);
        for x in 100..out.w as usize - 100 {
            assert!(alpha(x).abs_diff(mid) <= 1, "seam at {x}");
        }
    }

    #[test]
    fn stages_cover_the_whole_box() {
        for length in [1.0, 7.3, 16.0, 17.0, 151.2, 3780.0] {
            let stages = box_stages(length);
            let reach: f64 = stages.iter().map(|&(n, s)| n as f64 * s).next_back().unwrap();
            assert!((reach - length).abs() < 1e-6);
            assert!(stages[0].1 <= 1.0 + 1e-9);
        }
    }

    #[test]
    fn oversized_output_is_refused() {
        let gpu = Gpu::new().unwrap();
        let blur = Blur::Gaussian { sigma: 3000.0 };
        assert!(matches!(gpu.blur(&square(8, 8), &blur, 0.0), Err(Error::TooLarge(..))));
    }

    #[test]
    fn trim_keeps_position() {
        let mut img = Image { w: 10, h: 8, x: -3, y: -2, data: vec![0; 320] };
        img.data[(4 * 10 + 5) * 4 + 3] = 255;
        let t = trim(img);
        assert_eq!((t.w, t.h, t.x, t.y), (3, 3, 1, 1));
    }
}
