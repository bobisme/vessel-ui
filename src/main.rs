//! vessel-ui: a GPU-rendered, read-only live view of every vessel agent's
//! screen. Each pane keeps its terminal's rows × cols and gets whatever font
//! size makes that grid fit its tile.

mod agentbus;
mod boxdraw;
mod color;
mod gpu;
mod layout;
mod mirror;
mod scene;
mod text;
mod theme;
mod vessel;

use anyhow::{Context, Result};
use clap::Parser as _;
use mirror::{Options, Poller, Shared, SharedRef};
use scene::{Scene, View};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use text::Text;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

#[derive(clap::Parser, Debug)]
#[command(version, about)]
struct Cli {
    /// vessel server socket (defaults to the vessel CLI's choice).
    #[arg(long, env = "VESSEL_SOCKET")]
    socket: Option<PathBuf>,
    /// Only show agents carrying all of these labels.
    #[arg(long = "label", short = 'l')]
    labels: Vec<String>,
    /// Also show agents that have exited.
    #[arg(long)]
    all: bool,
    /// Font family (default: first installed of Berkeley Mono, JetBrains Mono, …).
    #[arg(long)]
    font: Option<String>,
    /// Screen polling rate (default 30).
    #[arg(long)]
    hz: Option<u32>,
    /// Settings file (default: ~/.config/vessel/ui.toml). Flags override it.
    #[arg(long, env = "VESSEL_UI_CONFIG")]
    config: Option<PathBuf>,
    /// Start zoomed into this agent (Esc or a click returns to the grid).
    #[arg(long)]
    zoom: Option<String>,
    /// Start filtered to agents with this label (click a label chip to change).
    #[arg(long)]
    filter: Option<String>,
    /// Don't read agent state from agentbus even if it is installed.
    #[arg(long)]
    no_agentbus: bool,
    /// Render one frame to this PNG and exit (no window).
    #[arg(long)]
    shot: Option<PathBuf>,
    /// Size for --shot, WIDTHxHEIGHT.
    #[arg(long, default_value = "1600x1000")]
    shot_size: String,
    /// Pointer position for --shot: X,Y in pixels, or a label to point at
    /// its first chip.
    #[arg(long, hide = true)]
    shot_hover: Option<String>,
    /// UI scale for --shot, like a HiDPI display's (--shot-size is in pixels).
    #[arg(long, hide = true, default_value_t = 1.0)]
    shot_scale: f32,
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,vessel_ui=info"),
    )
    .init();
    let cli = Cli::parse();
    let config_path = cli.config.clone().or_else(theme::path);
    let config = config_path.as_deref().map(theme::load).unwrap_or_default();
    let hz = cli.hz.or(config.hz).unwrap_or(30);
    let opts = Options {
        socket: cli
            .socket
            .clone()
            .unwrap_or_else(vessel::default_socket_path),
        labels: cli.labels.clone(),
        include_exited: cli.all,
        poll_interval: Duration::from_secs_f64(1.0 / f64::from(hz.clamp(1, 240))),
    };
    let shared: SharedRef = Arc::new(Mutex::new(Shared::default()));

    if let Some(path) = &cli.shot {
        return shot(&cli, opts, shared, path, config);
    }

    let event_loop = EventLoop::<()>::with_user_event().build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    if let Some(bin) = (!cli.no_agentbus).then(agentbus::locate).flatten() {
        let shared = shared.clone();
        let proxy = event_loop.create_proxy();
        std::thread::Builder::new()
            .name("agentbus".into())
            .spawn(move || {
                agentbus::run(bin, shared, Duration::from_secs(1), move || {
                    let _ = proxy.send_event(());
                });
            })?;
    }
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("vessel-poller".into())
            .spawn(move || {
                Poller::new(opts, shared).run(move || {
                    let _ = proxy.send_event(());
                })
            })?;
    }
    // Pick up edits to the settings file while running.
    let pending: Arc<Mutex<Option<theme::Config>>> = Arc::default();
    if let Some(path) = config_path {
        let pending = pending.clone();
        let proxy = event_loop.create_proxy();
        std::thread::Builder::new()
            .name("config-watch".into())
            .spawn(move || {
                let stamp = |p: &std::path::Path| {
                    std::fs::metadata(p)
                        .map(|m| (m.modified().ok(), m.len()))
                        .ok()
                };
                let mut last = stamp(&path);
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    let now = stamp(&path);
                    if now == last {
                        continue;
                    }
                    last = now;
                    log::info!("reloading {}", path.display());
                    *pending.lock().unwrap() = Some(theme::load(&path));
                    if proxy.send_event(()).is_err() {
                        break;
                    }
                }
            })?;
    }
    let mut app = App {
        cli_font: cli.font.clone(),
        config,
        pending,
        zoom: cli.zoom.clone(),
        filter: cli.filter.clone(),
        shared,
        win: None,
    };
    event_loop.run_app(&mut app)?;
    Ok(())
}

fn shot(
    cli: &Cli,
    opts: Options,
    shared: SharedRef,
    path: &PathBuf,
    config: theme::Config,
) -> Result<()> {
    let (w, h) = cli
        .shot_size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        .context("--shot-size must look like 1600x1000")?;
    let mut poller = Poller::new(opts, shared.clone());
    // Connect, list, then give every pane a chance to finish its first sync.
    // Spaced out so activity between polls shows up as it would live.
    for _ in 0..4 {
        poller.tick();
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some(bin) = (!cli.no_agentbus).then(agentbus::locate).flatten() {
        agentbus::poll_once(&bin, &shared);
    }

    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut gpu = gpu::Gpu::new(device, queue, format);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shot"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());

    let mut text = Text::new(cli.font.as_deref().or(config.font.as_deref()));
    let mut scene = Scene::new(config.theme);
    scene
        .theme
        .problems
        .extend(text.font_problem(cli.font.as_deref().or(config.font.as_deref())));
    let mut hover = cli.shot_hover.as_deref().and_then(|p| {
        p.split_once(',')
            .and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))
    });
    {
        let s = shared.lock().unwrap();
        // Twice, so hover effects can see the chips of the first frame.
        for pass in 0..2 {
            if pass == 1
                && let Some(label) = cli.shot_hover.as_deref().filter(|_| hover.is_none())
            {
                let (r, _) = scene
                    .chip_hits
                    .iter()
                    .find(|(_, l)| l == label)
                    .with_context(|| format!("--shot-hover: no chip labeled {label}"))?;
                hover = Some((r.x + r.w / 2.0, r.y + r.h / 2.0));
            }
            scene.build(
                &mut text,
                &s,
                &View {
                    size: (w, h),
                    scale: cli.shot_scale,
                    zoom: cli.zoom.as_deref(),
                    filter: cli.filter.as_deref(),
                    hover,
                    now: std::time::Instant::now(),
                },
            );
        }
    }
    gpu.upload(&text.uploads);
    text.uploads.clear();
    gpu.draw(&view, (w, h), &scene.quads, scene.theme.background);

    let row = (w * 4).div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
    let data = buf.slice(..).get_mapped_range()?;
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        let src = &data[(y * row) as usize..(y * row + w * 4) as usize];
        img.as_mut()[(y * w * 4) as usize..((y + 1) * w * 4) as usize].copy_from_slice(src);
    }
    img.save(path)?;
    let s = shared.lock().unwrap();
    for id in &s.order {
        let p = &s.panes[id];
        let (r, c) = p.parser.screen().size();
        println!("{id}: {c}x{r} {:?}", p.fidelity);
    }
    println!("wrote {}", path.display());
    Ok(())
}

struct App {
    /// `--font`, which beats the settings file.
    cli_font: Option<String>,
    /// Settings for the window not created yet.
    config: theme::Config,
    /// A reloaded settings file waiting to be applied.
    pending: Arc<Mutex<Option<theme::Config>>>,
    zoom: Option<String>,
    filter: Option<String>,
    shared: SharedRef,
    win: Option<Win>,
}

struct Win {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: gpu::Gpu,
    text: Text,
    /// The font family asked for, to tell whether a reload changed it.
    font: Option<String>,
    scene: Scene,
    zoom: Option<String>,
    filter: Option<String>,
    hover: Option<(f32, f32)>,
    last_frame: std::time::Instant,
}

impl Win {
    fn new(
        event_loop: &ActiveEventLoop,
        font: Option<String>,
        theme: theme::Theme,
    ) -> Result<Self> {
        let attrs = Window::default_attributes()
            .with_title("vessel")
            .with_inner_size(winit::dpi::LogicalSize::new(1400.0, 900.0));
        let window = Arc::new(event_loop.create_window(attrs)?);
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(
                Box::new(event_loop.owned_display_handle()),
            ));
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.remove_srgb_suffix() == *f)
            .unwrap_or(caps.formats[0]);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);
        Ok(Self {
            window,
            surface,
            config,
            gpu: gpu::Gpu::new(device, queue, format),
            text: Text::new(font.as_deref()),
            font,
            scene: Scene::new(theme),
            zoom: None,
            filter: None,
            hover: None,
            last_frame: std::time::Instant::now(),
        })
    }

    fn render(&mut self, shared: &SharedRef) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                self.window.request_redraw();
                return;
            }
            other => {
                log::debug!("skipping frame: {other:?}");
                return;
            }
        };
        {
            let s = shared.lock().unwrap();
            self.scene.build(
                &mut self.text,
                &s,
                &View {
                    size: (self.config.width, self.config.height),
                    scale: self.window.scale_factor() as f32,
                    zoom: self.zoom.as_deref(),
                    filter: self.filter.as_deref(),
                    hover: self.hover,
                    now: std::time::Instant::now(),
                },
            );
            let mut title = match s.order.len() {
                0 => "vessel".to_string(),
                1 => "vessel · 1 agent".to_string(),
                n => format!("vessel · {n} agents"),
            };
            if let Some(f) = &self.filter {
                title = format!("{title} · {f}");
            }
            self.window.set_title(&title);
        }
        self.last_frame = std::time::Instant::now();
        self.gpu.upload(&self.text.uploads);
        self.text.uploads.clear();
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.gpu.draw(
            &view,
            (self.config.width, self.config.height),
            &self.scene.quads,
            self.scene.theme.background,
        );
        self.window.pre_present_notify();
        self.gpu.queue.present(frame);
    }
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let font = self.cli_font.clone().or(self.config.font.clone());
        match Win::new(event_loop, font, self.config.theme.clone()) {
            Ok(mut w) => {
                let problem = w.text.font_problem(w.font.as_deref());
                w.scene.theme.problems.extend(problem);
                w.zoom = self.zoom.take();
                w.filter = self.filter.take();
                self.win = Some(w);
            }
            Err(e) => {
                eprintln!("vessel-ui: {e:#}");
                event_loop.exit();
            }
        }
    }

    /// Keep drawing at ~30 fps while something is fading; otherwise sleep
    /// until the poller or the user wakes us.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(w) = &self.win else { return };
        if w.scene.animating {
            let next = w.last_frame + Duration::from_millis(33);
            if std::time::Instant::now() >= next {
                w.window.request_redraw();
                event_loop.set_control_flow(ControlFlow::Wait);
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(next));
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, (): ()) {
        let Some(w) = self.win.as_mut() else { return };
        if let Some(c) = self.pending.lock().unwrap().take() {
            let font = self.cli_font.clone().or(c.font);
            if font != w.font {
                w.text = Text::new(font.as_deref());
                w.font = font;
            }
            w.scene.theme = c.theme;
            let problem = w.text.font_problem(w.font.as_deref());
            w.scene.theme.problems.extend(problem);
        }
        w.window.request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(w) = self.win.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                w.config.width = size.width.max(1);
                w.config.height = size.height.max(1);
                w.surface.configure(&w.gpu.device, &w.config);
                w.window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => w.window.request_redraw(),
            WindowEvent::RedrawRequested => w.render(&self.shared),
            WindowEvent::CursorMoved { position, .. } => {
                let p = (position.x as f32, position.y as f32);
                let under = |at: Option<(f32, f32)>| {
                    at.map(|(x, y)| {
                        (
                            w.scene.pane_at(x, y).map(str::to_string),
                            w.scene.chip_at(x, y).map(str::to_string),
                        )
                    })
                };
                let (before, after) = (under(w.hover), under(Some(p)));
                w.hover = Some(p);
                if before != after {
                    let on_chip = after.as_ref().is_some_and(|(_, c)| c.is_some());
                    w.window.set_cursor(if on_chip {
                        CursorIcon::Pointer
                    } else {
                        CursorIcon::Default
                    });
                    w.window.request_redraw();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                w.hover = None;
                w.window.request_redraw();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                // A chip filters to its label (again: clears); elsewhere a
                // click zooms into a pane or back out.
                let chip = w.hover.and_then(|(x, y)| w.scene.chip_at(x, y));
                if let Some(label) = chip.map(str::to_string) {
                    w.filter = (w.filter.as_ref() != Some(&label)).then_some(label);
                    w.zoom = None;
                } else if w.zoom.is_some() {
                    w.zoom = None;
                } else if let Some((x, y)) = w.hover {
                    w.zoom = w.scene.pane_at(x, y).map(str::to_string);
                }
                w.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        if w.zoom.take().is_none() {
                            w.filter = None;
                        }
                        w.window.request_redraw();
                    }
                    Key::Character(c) if c.as_str() == "q" => event_loop.exit(),
                    Key::Character(c) => {
                        // 1-9 zoom into the n-th pane.
                        if let Some(n) = c
                            .chars()
                            .next()
                            .and_then(|ch| ch.to_digit(10))
                            .filter(|n| *n > 0)
                        {
                            let s = self.shared.lock().unwrap();
                            let shown = scene::visible(&s, w.filter.as_deref());
                            if let Some(id) = shown.get(n as usize - 1) {
                                w.zoom = Some((*id).clone());
                                w.window.request_redraw();
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}
