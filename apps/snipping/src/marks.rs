//! Marks are separate from the captured pixels, even after Copy. The preview and PNG use
//! the same paths. Undo keeps changes to marks, never copies of the screen.
use crate::capture::bounds;
use doma_paint::{
    files,
    image::Flat,
    writing::{How, Writer, Writing},
};
use doma_toolkit::*;
use kurbo::{BezPath, Point as P, Shape};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Tool {
    #[default]
    Arrow,
    Text,
    Pen,
    Box,
    Erase,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShapeOf {
    Arrow(Point, Point),
    Box(Point, Point),
    Pen(Vec<Point>),
    Text(Point, String, Arc<Picture>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub color: Color,
    pub shape: ShapeOf,
}

impl Mark {
    pub fn start(tool: Tool, at: Point, color: Color) -> Self {
        let shape = match tool {
            Tool::Arrow => ShapeOf::Arrow(at, at),
            Tool::Box => ShapeOf::Box(at, at),
            _ => ShapeOf::Pen(vec![at]),
        };
        Self { color, shape }
    }

    pub fn extend(&mut self, to: Point) {
        match &mut self.shape {
            ShapeOf::Arrow(_, end) | ShapeOf::Box(_, end) => *end = to,
            ShapeOf::Pen(places) if places.last() != Some(&to) => places.push(to),
            _ => {}
        }
    }

    pub fn label(at: Point, words: String, color: Color, writer: &mut Writer) -> Self {
        let mut writing = Writing::new(0, 0, 2048, 1);
        writing.text = words.clone();
        let how = How {
            size: 18,
            bold: true,
            color: color.to_array(),
            ground: None,
        };
        let flat = writing.draw(how, writer);
        let wide = flat
            .pixels
            .chunks_exact(flat.width as usize)
            .filter_map(|row| row.iter().rposition(|p| p[3] != 0))
            .max()
            .unwrap_or_default()
            + 1;
        let pixels = flat
            .pixels
            .chunks_exact(flat.width as usize)
            .flat_map(|row| row[..wide].iter())
            .map(|p| color.faded(f32::from(p[3]) / 255.).premultiplied())
            .collect();
        let picture = Arc::new(Picture {
            width: wide as u32,
            height: flat.height as u32,
            pixels,
        });
        Self {
            color,
            shape: ShapeOf::Text(at, words, picture),
        }
    }

    /// Is the pointer close to the line itself? Clicking inside a box must still reach the marks it frames.
    pub fn hit(&self, p: Point) -> bool {
        let near = |a: Point, b: Point| {
            let (dx, dy) = (f64::from(b.x - a.x), f64::from(b.y - a.y));
            let (x, y) = (f64::from(p.x - a.x), f64::from(p.y - a.y));
            let t = ((dx * x + dy * y) / (dx * dx + dy * dy).max(1.)).clamp(0., 1.);
            (x - t * dx).hypot(y - t * dy) <= 6.
        };
        match &self.shape {
            ShapeOf::Text(at, _, pic) => bounds(pic).translate(at.x, at.y).contains(p),
            ShapeOf::Arrow(a, b) => near(*a, *b),
            ShapeOf::Pen(pts) => pts.windows(2).any(|w| near(w[0], w[1])) || near(pts[0], pts[0]),
            ShapeOf::Box(a, b) => {
                let (c, d) = (Point::new(a.x, b.y), Point::new(b.x, a.y));
                near(*a, c) || near(*a, d) || near(c, *b) || near(d, *b)
            }
        }
    }

    pub fn draw(&self, origin: Point, scale: f64, mut push: impl FnMut(Op)) {
        let at = |p: Point| {
            P::new(
                f64::from(origin.x) + f64::from(p.x) * scale,
                f64::from(origin.y) + f64::from(p.y) * scale,
            )
        };
        let mut path = BezPath::new();
        let color = self.color;
        let mut stroke = |path: BezPath, fill: bool| {
            let b = path.bounding_box();
            let bounds = Rect::from_edges(
                b.x0.floor() as i32,
                b.y0.floor() as i32,
                b.x1.ceil() as i32,
                b.y1.ceil() as i32,
            )
            .inset(-((scale * 6.).ceil() as i32));
            push(Op::Path {
                path: Arc::new(path),
                line: (!fill).then_some((scale as f32 * 3.).max(1.)),
                color,
                bounds,
            });
        };
        match &self.shape {
            ShapeOf::Arrow(a, b) => {
                let (a, b) = (at(*a), at(*b));
                let v = b - a;
                let length = v.hypot();
                if length < 0.01 {
                    return;
                }
                let dir = v / length;
                let head = (17. * scale).min(length * 0.65);
                let base = b - dir * head;
                let side = dir.turn_90() * (head * 0.42);
                path.move_to(a);
                path.line_to(base + dir * scale);
                stroke(path, false);
                let mut triangle = BezPath::new();
                triangle.move_to(b);
                triangle.line_to(base + side);
                triangle.line_to(base - side);
                triangle.close_path();
                stroke(triangle, true);
                return;
            }
            ShapeOf::Box(a, b) => {
                path.move_to(at(*a));
                path.line_to(at(Point::new(a.x, b.y)));
                path.line_to(at(*b));
                path.line_to(at(Point::new(b.x, a.y)));
                path.close_path();
            }
            ShapeOf::Pen(points) => {
                path.move_to(at(points[0]));
                for p in &points[1..] {
                    path.line_to(at(*p));
                }
                if points.len() == 1 {
                    path.line_to(at(points[0]) + kurbo::Vec2::new(scale, 0.));
                }
            }
            ShapeOf::Text(p, _, pic) => {
                let corner = at(*p);
                let span = |n: u32| (f64::from(n) * scale).round().max(1.) as i32;
                let rect = Rect::new(
                    corner.x.round() as i32,
                    corner.y.round() as i32,
                    span(pic.width),
                    span(pic.height),
                );
                let picture = if rect.size() == bounds(pic).size() {
                    pic.clone()
                } else {
                    Arc::new(resize(pic, rect.size()))
                };
                push(Op::Picture {
                    picture,
                    rect,
                    opacity: 1.,
                });
                return;
            }
        }
        stroke(path, false)
    }
}

#[derive(Clone)]
pub struct Document {
    pub picture: Arc<Picture>,
    pub marks: Vec<Arc<Mark>>,
    undo: Vec<(usize, Option<Arc<Mark>>, bool)>,
}

impl Document {
    pub fn new(picture: Arc<Picture>) -> Self {
        Self {
            picture,
            marks: vec![],
            undo: vec![],
        }
    }
    pub fn change(&mut self, index: Option<usize>, mark: Option<Mark>) {
        let at = index.unwrap_or(self.marks.len());
        let before = index.map(|_| self.marks.remove(at));
        self.undo.push((at, before, mark.is_some()));
        if let Some(mark) = mark {
            self.marks.insert(at, Arc::new(mark));
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn undo(&mut self) {
        if let Some((at, before, added)) = self.undo.pop() {
            if added {
                self.marks.remove(at);
            }
            if let Some(old) = before {
                self.marks.insert(at, old);
            }
        }
    }

    pub fn png(&self, quick: bool) -> Result<Vec<u8>, String> {
        let rect = bounds(&self.picture);
        let mut pixels = vec![[0; 4]; rect.area() as usize];
        let mut ops = vec![Op::Picture {
            picture: self.picture.clone(),
            rect,
            opacity: 1.,
        }];
        for mark in &self.marks {
            mark.draw(Point::default(), 1., |op| ops.push(op));
        }
        let mut canvas = Canvas {
            pixels: pixels.as_flattened_mut(),
            size: rect.size(),
        };
        Painter::new().paint(
            &[Drawn {
                key: 1,
                clip: rect,
                ops,
            }],
            &Region::of(rect),
            &mut canvas,
            true,
        );
        // The compositor and toolkit use premultiplied RGBA. A PNG stores straight RGBA.
        for pixel in &mut pixels {
            let alpha = u32::from(pixel[3]);
            if (1..255).contains(&alpha) {
                for part in &mut pixel[..3] {
                    *part = ((u32::from(*part) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        files::encode(
            Flat {
                width: rect.width,
                height: rect.height,
                pixels,
            },
            files::Form::Png,
            quick,
        )
    }
}
