use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Axis-aligned box `[x0, y0, x1, y1]` in PDF points (1/72 inch), origin at the
/// top left of the page, y growing downwards.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(from = "[f32; 4]", into = "[f32; 4]")]
pub struct BBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl From<[f32; 4]> for BBox {
    fn from(a: [f32; 4]) -> Self {
        BBox::new(a[0], a[1], a[2], a[3])
    }
}

impl From<BBox> for [f32; 4] {
    fn from(b: BBox) -> Self {
        [b.x0, b.y0, b.x1, b.y1]
    }
}

impl BBox {
    /// Creates a box, normalising the corner order.
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        BBox {
            x0: x0.min(x1),
            y0: y0.min(y1),
            x1: x0.max(x1),
            y1: y0.max(y1),
        }
    }

    pub fn width(&self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }

    pub fn area(&self) -> f32 {
        self.width() * self.height()
    }

    pub fn center(&self) -> (f32, f32) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }

    pub fn intersection(&self, o: &BBox) -> Option<BBox> {
        let x0 = self.x0.max(o.x0);
        let y0 = self.y0.max(o.y0);
        let x1 = self.x1.min(o.x1);
        let y1 = self.y1.min(o.y1);
        (x1 > x0 && y1 > y0).then_some(BBox { x0, y0, x1, y1 })
    }

    pub fn union(&self, o: &BBox) -> BBox {
        BBox {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    /// Union of many boxes; `None` for an empty iterator.
    pub fn union_all<'a>(boxes: impl IntoIterator<Item = &'a BBox>) -> Option<BBox> {
        boxes.into_iter().fold(None, |acc: Option<BBox>, b| {
            Some(match acc {
                None => *b,
                Some(a) => a.union(b),
            })
        })
    }

    /// Intersection over union.
    pub fn iou(&self, o: &BBox) -> f32 {
        let inter = self.intersection(o).map(|b| b.area()).unwrap_or(0.0);
        let uni = self.area() + o.area() - inter;
        if uni <= 0.0 { 0.0 } else { inter / uni }
    }

    /// Share of `self`'s area that lies inside `other` (0..=1).
    pub fn covered_by(&self, other: &BBox) -> f32 {
        let a = self.area();
        if a <= 0.0 {
            let (cx, cy) = self.center();
            return if other.contains_point(cx, cy) {
                1.0
            } else {
                0.0
            };
        }
        self.intersection(other)
            .map(|b| b.area() / a)
            .unwrap_or(0.0)
    }

    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }

    /// Grows the box by `m` points on every side, clamped to `[0, w] x [0, h]`.
    pub fn expand(&self, m: f32, w: f32, h: f32) -> BBox {
        BBox {
            x0: (self.x0 - m).max(0.0),
            y0: (self.y0 - m).max(0.0),
            x1: (self.x1 + m).min(w),
            y1: (self.y1 + m).min(h),
        }
    }

    /// Scales from one coordinate space to another (for example pixels to points).
    pub fn scale(&self, sx: f32, sy: f32) -> BBox {
        BBox {
            x0: self.x0 * sx,
            y0: self.y0 * sy,
            x1: self.x1 * sx,
            y1: self.y1 * sy,
        }
    }

    /// Vertical overlap ratio relative to the smaller height.
    pub fn v_overlap(&self, o: &BBox) -> f32 {
        let top = self.y0.max(o.y0);
        let bot = self.y1.min(o.y1);
        let h = self.height().min(o.height());
        if h <= 0.0 {
            0.0
        } else {
            ((bot - top).max(0.0) / h).min(1.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iou_and_cover() {
        let a = BBox::new(0.0, 0.0, 10.0, 10.0);
        let b = BBox::new(5.0, 5.0, 15.0, 15.0);
        assert!((a.iou(&b) - 25.0 / 175.0).abs() < 1e-6);
        assert!((a.covered_by(&b) - 0.25).abs() < 1e-6);
        assert_eq!(a.union(&b), BBox::new(0.0, 0.0, 15.0, 15.0));
    }

    #[test]
    fn serde_as_array() {
        let a = BBox::new(1.0, 2.0, 3.0, 4.0);
        assert_eq!(serde_json::to_string(&a).unwrap(), "[1.0,2.0,3.0,4.0]");
        let b: BBox = serde_json::from_str("[3,4,1,2]").unwrap();
        assert_eq!(b, a);
    }
}
