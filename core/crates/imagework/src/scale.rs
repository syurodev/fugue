//! How large a picture a model keeps.

/// The side of one visual token, in pixels.
const PATCH: u64 = 28;

/// What a model keeps of an image before it scales it down itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keep {
    /// The longest side.
    pub long_edge: u32,
    /// The most visual tokens, squares of 28 pixels.
    pub patches: u32,
}

impl Keep {
    /// The size of `width` x `height` after the least scaling down that the model keeps whole.
    /// A size it keeps already is returned as it is.
    pub fn fit(self, width: u32, height: u32) -> (u32, u32) {
        let long = width.max(height).max(1);
        let mut scale = (f64::from(self.long_edge.max(1)) / f64::from(long)).min(1.0);
        loop {
            let side = |of: u32| ((f64::from(of) * scale).round() as u32).max(1);
            let (w, h) = (side(width), side(height));
            let patches = u64::from(w).div_ceil(PATCH) * u64::from(h).div_ceil(PATCH);
            if patches <= u64::from(self.patches.max(1)) || (w, h) == (1, 1) {
                return (w, h);
            }
            scale *= 0.995;
        }
    }

    /// Whether the model keeps `width` x `height` whole.
    pub fn holds(self, width: u32, height: u32) -> bool {
        self.fit(width, height) == (width, height)
    }
}
