use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, Layout, LayoutContext,
    PositionedLayoutItem, StyleProperty,
};
use std::collections::HashMap;
use std::sync::Arc;
use vello_common::color::palette::css::WHITE;
use vello_common::color::{AlphaColor, Srgb};
use vello_common::glyph::Glyph;
use vello_common::kurbo::{Affine, BezPath, Circle, Point, Rect, RoundedRect, Shape, Stroke};
use vello_common::peniko::{Brush, Color, Fill};
use vello_hybrid::{Renderer, Scene};
use winit::application::ApplicationHandler;
use winit::event::*;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

#[derive(Clone, Copy, Debug, PartialEq)]
struct ColorBrush {
    color: AlphaColor<Srgb>,
}

impl Default for ColorBrush {
    fn default() -> Self {
        Self { color: WHITE }
    }
}

// Node structure
#[derive(Clone)]
pub struct Node {
    pub id: usize,
    pub pos: Point,
    pub size: (f64, f64),
    pub title: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

impl Node {
    pub fn new(id: usize, pos: Point, title: &str, inputs: Vec<&str>, outputs: Vec<&str>) -> Self {
        Self {
            id,
            pos,
            size: (
                180.0,
                100.0 + (inputs.len().max(outputs.len()) as f64 * 25.0),
            ),
            title: title.to_string(),
            inputs: inputs.iter().map(|s| s.to_string()).collect(),
            outputs: outputs.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn contains(&self, pt: Point) -> bool {
        pt.x >= self.pos.x
            && pt.x <= self.pos.x + self.size.0
            && pt.y >= self.pos.y
            && pt.y <= self.pos.y + self.size.1
    }

    pub fn input_socket_pos(&self, idx: usize) -> Point {
        Point::new(self.pos.x, self.pos.y + 50.0 + idx as f64 * 25.0)
    }

    pub fn output_socket_pos(&self, idx: usize) -> Point {
        Point::new(
            self.pos.x + self.size.0,
            self.pos.y + 50.0 + idx as f64 * 25.0,
        )
    }
}

// Connection between nodes
pub struct Connection {
    pub from_node: usize,
    pub from_output: usize,
    pub to_node: usize,
    pub to_input: usize,
}

// Application state
struct App {
    window: Option<Arc<Window>>,
    context: Option<RenderContext>,
    nodes: Vec<Node>,
    connections: Vec<Connection>,
    camera: Affine,
    dragging_node: Option<usize>,
    drag_start: Point,
    panning: bool,
    pan_start: Point,
    cursor_position: Point,
    layout_context: LayoutContext<ColorBrush>,
    font_context: FontContext,
    text_cache: HashMap<String, Layout<ColorBrush>>,
    last_cursor_position: Point,
}

struct RenderContext {
    renderer: Renderer,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
}

impl App {
    fn new() -> Self {
        let nodes = vec![
            Node::new(
                0,
                Point::new(100.0, 100.0),
                "Input",
                vec![],
                vec!["Value", "Color"],
            ),
            Node::new(
                1,
                Point::new(400.0, 80.0),
                "Transform",
                vec!["Input", "Factor"],
                vec!["Output"],
            ),
            Node::new(
                2,
                Point::new(400.0, 250.0),
                "Color Mix",
                vec!["Color A", "Color B", "Mix"],
                vec!["Result"],
            ),
            Node::new(3, Point::new(700.0, 150.0), "Output", vec!["Final"], vec![]),
        ];

        // Create example connections
        let connections = vec![
            Connection {
                from_node: 0,
                from_output: 0,
                to_node: 1,
                to_input: 0,
            },
            Connection {
                from_node: 0,
                from_output: 1,
                to_node: 2,
                to_input: 0,
            },
            Connection {
                from_node: 1,
                from_output: 0,
                to_node: 3,
                to_input: 0,
            },
        ];

        Self {
            window: None,
            context: None,
            nodes,
            connections,
            camera: Affine::IDENTITY,
            dragging_node: None,
            drag_start: Point::ZERO,
            panning: false,
            pan_start: Point::ZERO,
            cursor_position: Point::ZERO,
            layout_context: LayoutContext::new(),
            font_context: FontContext::new(),
            text_cache: HashMap::new(),
            last_cursor_position: Point::ZERO,
        }
    }

    fn get_or_create_text_layout(&mut self, text: &str, zoom_scale: f64) -> &Layout<ColorBrush> {
        let cache_key = format!("{}:{}", text, zoom_scale);
        if !self.text_cache.contains_key(&cache_key) {
            let mut builder =
                self.layout_context
                    .ranged_builder(&mut self.font_context, text, 1.0, true);
            builder.push_default(FontFamily::parse("JetBrainsMono Nerd Font Mono").unwrap());
            builder.push_default(StyleProperty::LineHeight(
                parley::LineHeight::FontSizeRelative(1.3),
            ));
            builder.push_default(StyleProperty::FontSize((18.0 * zoom_scale) as f32));

            let mut layout: Layout<ColorBrush> = builder.build(text);
            let max_advance = Some((400.0 * zoom_scale) as f32);
            layout.break_all_lines(max_advance);
            layout.align(max_advance, Alignment::Justify, AlignmentOptions::default());

            self.text_cache.insert(cache_key.clone(), layout);
        }

        self.text_cache.get(&cache_key).unwrap()
    }

    fn screen_to_world(&self, pt: Point) -> Point {
        self.camera.inverse() * pt
    }

    fn render(&mut self) {
        if self.dragging_node.is_none() {
            let node_titles: Vec<String> = self.nodes.iter().map(|n| n.title.clone()).collect();
            let zoom_scale = self.camera.as_coeffs()[0].hypot(self.camera.as_coeffs()[1]);
            for title in &node_titles {
                self.get_or_create_text_layout(title, zoom_scale);
            }
        }

        let zoom_scale = self.camera.as_coeffs()[0].hypot(self.camera.as_coeffs()[1]);
        let node_titles: Vec<String> = self.nodes.iter().map(|node| node.title.clone()).collect();
        let node_title_layouts: Vec<_> = node_titles
            .iter()
            .map(|title| {
                (
                    title.clone(),
                    self.get_or_create_text_layout(title, zoom_scale) as *const Layout<ColorBrush>,
                )
            })
            .collect();

        if let Some(ctx) = &mut self.context {
            let width = ctx.config.width;
            let height = ctx.config.height;

            let surface_texture = ctx
                .surface
                .get_current_texture()
                .expect("failed to get surface texture");
            let mut scene = Scene::new(width as u16, height as u16);

            // Background
            scene.set_transform(Affine::IDENTITY);
            scene.set_fill_rule(Fill::NonZero);

            scene.set_paint(Brush::Solid(Color::from_rgb8(40, 40, 45)));
            scene.fill_rect(&Rect::new(0.0, 0.0, width as f64, height as f64));

            let transform = self.camera;

            let view_bounds = {
                let inv = self.camera.inverse();
                let tl = inv * Point::new(0.0, 0.0);
                let br = inv * Point::new(width as f64, height as f64);
                (tl, br)
            };

            let grid_step = 50.0;
            let start_x = ((view_bounds.0.x / grid_step).floor() as i32 - 1) * grid_step as i32;
            let end_x = ((view_bounds.1.x / grid_step).ceil() as i32 + 1) * grid_step as i32;
            let start_y = ((view_bounds.0.y / grid_step).floor() as i32 - 1) * grid_step as i32;
            let end_y = ((view_bounds.1.y / grid_step).ceil() as i32 + 1) * grid_step as i32;

            for x in (start_x..=end_x).step_by(grid_step as usize) {
                let mut path = BezPath::new();
                path.move_to((x as f64, view_bounds.0.y - 100.0));
                path.line_to((x as f64, view_bounds.1.y + 100.0));
                scene.set_stroke(Stroke::new(1.0));
                scene.set_transform(transform);
                scene.set_paint(Brush::Solid(Color::from_rgba8(60, 60, 65, 100)));
                scene.stroke_path(&path);
            }

            for y in (start_y..=end_y).step_by(grid_step as usize) {
                let mut path = BezPath::new();
                path.move_to((view_bounds.0.x - 100.0, y as f64));
                path.line_to((view_bounds.1.x + 100.0, y as f64));
                scene.set_stroke(Stroke::new(1.0));
                scene.set_transform(transform);
                scene.set_paint(Brush::Solid(Color::from_rgba8(60, 60, 65, 100)));
                scene.stroke_path(&path);
            }

            for conn in &self.connections {
                if let (Some(from_node), Some(to_node)) = (
                    self.nodes.iter().find(|n| n.id == conn.from_node),
                    self.nodes.iter().find(|n| n.id == conn.to_node),
                ) {
                    let start = from_node.output_socket_pos(conn.from_output);
                    let end = to_node.input_socket_pos(conn.to_input);

                    let dx = (end.x - start.x) * 0.5;
                    let cp1 = Point::new(start.x + dx, start.y);
                    let cp2 = Point::new(end.x - dx, end.y);

                    let mut path = BezPath::new();
                    path.move_to(start);
                    path.curve_to(cp1, cp2, end);

                    scene.set_stroke(Stroke::new(3.0));
                    scene.set_transform(transform);
                    scene.set_paint(Brush::Solid(Color::from_rgb8(100, 150, 255)));
                    scene.stroke_path(&path);
                }
            }

            for node in &self.nodes {
                // Node body
                let node_rect = RoundedRect::from_rect(
                    Rect::new(
                        node.pos.x,
                        node.pos.y,
                        node.pos.x + node.size.0,
                        node.pos.y + node.size.1,
                    ),
                    8.0,
                );

                scene.set_fill_rule(Fill::NonZero);
                scene.set_paint(Brush::Solid(Color::from_rgb8(60, 60, 70)));
                scene.set_transform(transform);
                scene.fill_path(&node_rect.to_path(0.1));

                scene.set_stroke(Stroke::new(2.0));
                scene.set_transform(transform);
                scene.set_paint(Brush::Solid(Color::from_rgb8(80, 80, 90)));
                scene.stroke_path(&node_rect.to_path(0.1));

                // Node header and title rendered in screen space
                let node_screen_pos = self.camera * node.pos;
                // Calculate zoom scale from camera affine (assume uniform scaling)
                let zoom_scale = self.camera.as_coeffs()[0].hypot(self.camera.as_coeffs()[1]);
                let header_width = node.size.0 * zoom_scale;
                let header_height = 30.0 * zoom_scale;
                let header_screen_rect = RoundedRect::from_rect(
                    Rect::new(
                        node_screen_pos.x,
                        node_screen_pos.y,
                        node_screen_pos.x + header_width,
                        node_screen_pos.y + header_height,
                    ),
                    8.0 * zoom_scale,
                );

                scene.set_fill_rule(Fill::NonZero);
                scene.set_paint(Brush::Solid(Color::from_rgb8(80, 80, 90)));
                scene.set_transform(Affine::IDENTITY);
                scene.fill_path(&header_screen_rect.to_path(0.1));

                // Node title (rendered in screen space)
                {
                    // Find precomputed layout for this node
                    let layout_ptr = node_title_layouts
                        .iter()
                        .find(|(title, _)| title == &node.title)
                        .unwrap()
                        .1;
                    let layout = unsafe { &*layout_ptr };

                    for line in layout.lines() {
                        for item in line.items() {
                            if let PositionedLayoutItem::GlyphRun(glyph_run) = item {
                                let mut run_x = node_screen_pos.x as f32 + 8.0 - glyph_run.offset();
                                let run_y = node_screen_pos.y as f32 + 4.0 + glyph_run.baseline();
                                let glyphs = glyph_run.glyphs().map(|glyph| {
                                    let glyph_x = run_x + glyph.x;
                                    let glyph_y = run_y - glyph.y;
                                    run_x += glyph.advance;

                                    Glyph {
                                        id: glyph.id,
                                        x: glyph_x,
                                        y: glyph_y,
                                    }
                                });

                                let run = glyph_run.run();
                                let font = run.font();
                                let font_size = run.font_size();
                                let normalized_coords =
                                    bytemuck::cast_slice(run.normalized_coords());

                                let style = glyph_run.style();
                                scene.set_paint(style.brush.color);
                                scene
                                    .glyph_run(font)
                                    .glyph_transform(Affine::IDENTITY)
                                    .font_size(font_size)
                                    .normalized_coords(normalized_coords)
                                    .hint(true)
                                    .fill_glyphs(glyphs);
                            }
                        }
                    }
                }

                for (i, _input) in node.inputs.iter().enumerate() {
                    let pos = node.input_socket_pos(i);
                    scene.set_transform(transform);
                    scene.set_fill_rule(Fill::NonZero);
                    scene.set_paint(Brush::Solid(Color::from_rgb8(255, 200, 100)));
                    scene.fill_path(&Circle::new(pos, 6.0).to_path(0.1));
                }

                for (i, _output) in node.outputs.iter().enumerate() {
                    let pos = node.output_socket_pos(i);
                    scene.set_transform(transform);
                    scene.set_fill_rule(Fill::NonZero);
                    scene.set_paint(Brush::Solid(Color::from_rgb8(100, 200, 255)));
                    scene.fill_path(&Circle::new(pos, 6.0).to_path(0.1));
                }
            }

            let render_size = vello_hybrid::RenderSize { width, height };
            let mut encoder = ctx
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Vello Render"),
                });
            let surface_view = surface_texture
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            ctx.renderer
                .render(
                    &scene,
                    &ctx.device,
                    &ctx.queue,
                    &mut encoder,
                    &render_size,
                    &surface_view,
                )
                .unwrap();

            ctx.queue.submit(Some(encoder.finish()));

            surface_texture.present();
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let window_attr = Window::default_attributes()
            .with_title("Flowtr Node Graph Editor")
            .with_inner_size(winit::dpi::LogicalSize::new(1200, 800));

        let window = Arc::new(event_loop.create_window(window_attr).unwrap());

        let size = window.inner_size();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let surface = instance.create_surface(window.clone()).unwrap();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .unwrap();

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            ..Default::default()
        }))
        .unwrap();

        let surface_caps = surface.get_capabilities(&adapter);
        let surface_format = surface_caps
            .formats
            .iter()
            .find(|f| matches!(f, wgpu::TextureFormat::Rgba8Unorm))
            .or_else(|| surface_caps.formats.first())
            .copied()
            .unwrap_or(wgpu::TextureFormat::Rgba8Unorm);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST,
            format: surface_format,
            width: size.width,
            height: size.height,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let renderer = vello_hybrid::Renderer::new(
            &device,
            &vello_hybrid::RenderTargetConfig {
                format: config.format,
                width: config.width,
                height: config.height,
            },
        );

        self.context = Some(RenderContext {
            renderer,
            surface,
            device,
            queue,
            config,
        });
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(ctx) = &mut self.context {
                    ctx.config.width = size.width;
                    ctx.config.height = size.height;
                    ctx.surface.configure(&ctx.device, &ctx.config);
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.render();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Left {
                    match state {
                        ElementState::Pressed => {
                            let world_pt = self.screen_to_world(self.cursor_position);

                            // Check if clicking on a node
                            for node in self.nodes.iter().rev() {
                                if node.contains(world_pt) {
                                    self.dragging_node = Some(node.id);
                                    self.drag_start = world_pt - node.pos.to_vec2();
                                    break;
                                }
                            }
                        }
                        ElementState::Released => {
                            self.dragging_node = None;
                        }
                    }
                } else if button == MouseButton::Middle {
                    match state {
                        ElementState::Pressed => {
                            self.panning = true;
                            self.pan_start = self.cursor_position;
                        }
                        ElementState::Released => {
                            self.panning = false;
                        }
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let pt = Point::new(position.x, position.y);
                self.cursor_position = pt;

                if let Some(node_id) = self.dragging_node {
                    // Only redraw if cursor moved significantly
                    let distance = (pt - self.last_cursor_position).hypot();
                    if distance > 2.0 {
                        // Only redraw if moved more than 2 pixels
                        let world_pt = self.screen_to_world(pt);
                        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
                            node.pos = world_pt - self.drag_start.to_vec2();
                        }
                        self.last_cursor_position = pt;
                        if let Some(window) = &self.window {
                            window.request_redraw();
                        }
                    }
                } else if self.panning {
                    let delta = pt - self.pan_start;
                    self.camera = Affine::translate(delta) * self.camera;
                    self.pan_start = pt;
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let zoom_delta = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64 * 0.1,
                    MouseScrollDelta::PixelDelta(pos) => pos.y * 0.01,
                };

                if let Some(window) = &self.window {
                    let pt = self.cursor_position;

                    let zoom = 1.0 + zoom_delta;
                    self.camera = Affine::translate(pt.to_vec2())
                        * Affine::scale(zoom)
                        * Affine::translate(-pt.to_vec2())
                        * self.camera;

                    window.request_redraw();
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = App::new();
    event_loop.run_app(&mut app).unwrap();
}
