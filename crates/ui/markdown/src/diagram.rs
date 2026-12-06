use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
    ui::ComputedUiRenderTargetInfo,
    window::RequestRedraw,
};
use merman::{
    OperationControl, RenderOutput, RenderRequest, RenderedDocument, Renderer, SvgRequest,
    svg::export::RasterOptions,
};
use std::{sync::Arc, time::Duration};

const RENDER_DEADLINE: Duration = Duration::from_secs(4);

#[derive(Component)]
struct Diagram {
    source: DiagramSource,
    requested: Option<RasterTarget>,
    task: Option<Task<Option<RenderedDiagram>>>,
}

#[derive(Clone)]
enum DiagramSource {
    Mermaid(Arc<str>),
    Document {
        document: Arc<RenderedDocument>,
        logical_width: f32,
    },
}

#[derive(Clone, Copy, PartialEq)]
struct RasterTarget {
    scale: f32,
    width: u32,
}

impl RasterTarget {
    fn fit(self, logical_width: f32) -> Self {
        Self {
            width: self.width.min((logical_width * self.scale).ceil() as u32),
            ..self
        }
    }
}

struct RenderedDiagram {
    document: Arc<RenderedDocument>,
    logical_width: f32,
    image: Image,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, update_diagrams);
}

pub(super) fn scene(source: String, font: &Handle<Font>) -> impl Scene + use<> {
    let fallback = crate::view::literal(source.clone(), font);
    let source = Arc::<str>::from(source);
    bsn! {
        Name("MarkdownMermaid")
        Node { width: percent(100), max_width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        Children [@{fallback}]
        template(move |_| Ok(Diagram {
            source: DiagramSource::Mermaid(Arc::clone(&source)),
            requested: None,
            task: None,
        }))
    }
}

fn render(source: DiagramSource, target: RasterTarget) -> Option<RenderedDiagram> {
    let control = OperationControl::new().with_deadline(RENDER_DEADLINE);
    let (document, logical_width) = match source {
        DiagramSource::Mermaid(source) => {
            let request = RenderRequest::document(&source, control.clone(), SvgRequest::default());
            let RenderOutput::Document(Some(document)) = Renderer::new().render(request).ok()?
            else {
                return None;
            };
            (Arc::new(document), None)
        }
        DiagramSource::Document {
            document,
            logical_width,
        } => (document, Some(logical_width)),
    };
    let mut options = RasterOptions {
        scale: target.scale,
        ..default()
    };
    options.size_limit.max_width = Some(
        options
            .size_limit
            .max_width
            .unwrap_or(target.width)
            .min(target.width),
    );
    let output = document.export_png(&options, control).ok()?;
    let logical_width = logical_width.unwrap_or_else(|| {
        let plan = output.plan();
        (plan.requested_width_px / plan.requested_scale).ceil() as f32
    });
    let decoded =
        image::load_from_memory_with_format(output.bytes(), image::ImageFormat::Png).ok()?;
    Some(RenderedDiagram {
        document,
        logical_width,
        image: Image::from_dynamic(decoded, true, RenderAssetUsages::RENDER_WORLD),
    })
}

fn update_diagrams(
    mut diagrams: Query<(
        Entity,
        &ComputedNode,
        &ComputedUiRenderTargetInfo,
        &mut Node,
        Option<&Children>,
        Option<&mut ImageNode>,
        &mut Diagram,
    )>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, layout, render_target, mut node, children, displayed, mut diagram) in &mut diagrams
    {
        let mut target = RasterTarget {
            scale: render_target.scale_factor(),
            width: layout.unrounded_size().x.ceil() as u32,
        };
        if target.width == 0 {
            continue;
        }
        if let DiagramSource::Document { logical_width, .. } = diagram.source {
            target = target.fit(logical_width);
        }
        if let Some(task) = &mut diagram.task {
            redraw.write(RequestRedraw);
            let Some(result) = check_ready(task) else {
                continue;
            };
            diagram.task = None;
            if let Some(result) = result {
                target = target.fit(result.logical_width);
                diagram.requested = diagram
                    .requested
                    .map(|request| request.fit(result.logical_width));
                diagram.source = DiagramSource::Document {
                    document: result.document,
                    logical_width: result.logical_width,
                };
                if displayed.is_none() || diagram.requested == Some(target) {
                    let size = result.image.size_f32();
                    let display = ImageNode {
                        image: images.add(result.image),
                        // Retain the texture dimensions for layout after extraction to the render world.
                        rect: Some(Rect::from_corners(Vec2::ZERO, size)),
                        ..default()
                    };
                    if let Some(mut displayed) = displayed {
                        *displayed = display;
                    } else {
                        let fallback = children
                            .and_then(|children| children.first())
                            .copied()
                            .unwrap_or_else(|| panic!("Mermaid diagram has no fallback text"));
                        commands.entity(fallback).despawn();
                        node.width = Val::Px(result.logical_width);
                        commands
                            .entity(entity)
                            .insert((Name::new("MarkdownMermaidImage"), display));
                    }
                }
            }
        }
        if diagram.requested != Some(target) {
            let source = diagram.source.clone();
            diagram.requested = Some(target);
            diagram.task =
                Some(AsyncComputeTaskPool::get().spawn(async move { render(source, target) }));
            redraw.write(RequestRedraw);
        }
    }
}
