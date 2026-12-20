//! velato's drawing calls onto a vello_cpu context: the Vello scene velato builds for the GPU,
//! rasterized on the CPU instead.

use std::collections::HashMap;
use std::sync::Arc;

use velato::model::{ImageAsset, fixed};
use velato::{BlurEdgeMode, FilterEffect, FilterLayerResult, RenderSink};
use vello_cpu::RenderContext;
use vello_cpu::filter_effects::{EdgeMode, Filter, FilterPrimitive};
use vello_cpu::kurbo::{Affine, BezPath, Rect, Shape};
use vello_cpu::peniko::{BlendMode, Brush, Fill, ImageSampler};
use vello_cpu::{Image, ImageSource, PaintType, Pixmap};

/// Flattening tolerance of shapes that are not paths already (ellipses, rects), in pixels.
const TOLERANCE: f64 = 0.1;

pub(crate) struct CpuSink<'a> {
    pub context: &'a mut RenderContext,
    pub images: &'a HashMap<String, Arc<Pixmap>>,
}

fn path(shape: &impl Shape) -> BezPath {
    shape.path_elements(TOLERANCE).collect()
}

fn paint(brush: &Brush) -> Option<PaintType> {
    match brush {
        Brush::Solid(color) => Some(PaintType::Solid(*color)),
        Brush::Gradient(gradient) => Some(PaintType::Gradient(gradient.clone())),
        // velato draws image layers through `draw_image`, never with an image brush.
        Brush::Image(_) => None,
    }
}

impl RenderSink for CpuSink<'_> {
    fn push_layer(
        &mut self,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        shape: &impl Shape,
    ) {
        self.context.set_transform(transform);
        self.context.set_fill_rule(Fill::NonZero);
        self.context.push_layer(
            Some(&path(shape)),
            Some(blend.into()),
            Some(alpha),
            None,
            None,
        );
    }

    fn push_clip_layer(&mut self, transform: Affine, shape: &impl Shape) {
        self.context.set_transform(transform);
        self.context.set_fill_rule(Fill::NonZero);
        self.context.push_clip_layer(&path(shape));
    }

    fn pop_layer(&mut self) {
        self.context.pop_layer();
    }

    fn push_filter(&mut self, transform: Affine, effect: &FilterEffect) -> FilterLayerResult {
        let primitive = match *effect {
            FilterEffect::GaussianBlur {
                std_deviation,
                edge_mode,
            } => FilterPrimitive::GaussianBlur {
                std_deviation_x: std_deviation.x as f32,
                std_deviation_y: std_deviation.y as f32,
                edge_mode: match edge_mode {
                    BlurEdgeMode::Duplicate => EdgeMode::Duplicate,
                    BlurEdgeMode::Wrap => EdgeMode::Wrap,
                },
            },
            FilterEffect::DropShadow {
                color,
                offset,
                std_deviation,
            } => FilterPrimitive::DropShadow {
                dx: offset.x as f32,
                dy: offset.y as f32,
                std_deviation: std_deviation as f32,
                color,
                edge_mode: EdgeMode::None,
            },
            // A colour matrix, which vello_cpu does not have yet (prepare.rs warns).
            FilterEffect::Fill { .. } | FilterEffect::Tint { .. } => {
                return FilterLayerResult::Unsupported;
            }
        };
        self.context.set_transform(transform);
        self.context
            .push_filter_layer(Filter::from_primitive(primitive));
        FilterLayerResult::Pushed
    }

    fn draw(
        &mut self,
        stroke: Option<&fixed::Stroke>,
        transform: Affine,
        brush: &Brush,
        shape: &impl Shape,
    ) {
        let Some(paint) = paint(brush) else {
            return;
        };
        self.context.set_transform(transform);
        self.context.set_paint(paint);
        let path = path(shape);
        match stroke {
            Some(stroke) => {
                self.context.set_stroke(stroke.clone());
                self.context.stroke_path(&path);
            }
            None => {
                self.context.set_fill_rule(Fill::NonZero);
                self.context.fill_path(&path);
            }
        }
    }

    fn draw_image(&mut self, asset: &ImageAsset, mut transform: Affine, alpha: f64) {
        let Some(pixmap) = self.images.get(&asset.id) else {
            return;
        };
        let (width, height) = (f64::from(pixmap.width()), f64::from(pixmap.height()));
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        // As velato's Vello sink: an image whose decoded size differs from its authored size
        // is fitted into the authored box, centred.
        if let Some((box_width, box_height)) = asset
            .width
            .zip(asset.height)
            .filter(|(w, h)| *w > 0.0 && *h > 0.0)
        {
            let scale = (box_width / width).min(box_height / height);
            let offset = (
                (box_width - width * scale) * 0.5,
                (box_height - height * scale) * 0.5,
            );
            transform *= Affine::translate(offset) * Affine::scale(scale);
        }
        let alpha = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let image = Image {
            image: ImageSource::Pixmap(pixmap.clone()),
            sampler: ImageSampler::default().with_alpha(alpha),
        };
        self.context.set_transform(transform);
        self.context.set_paint(PaintType::Image(image));
        self.context.fill_rect(&Rect::new(0.0, 0.0, width, height));
    }
}
