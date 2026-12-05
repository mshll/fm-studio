use fm_studio_engine::{FadeShape, Span, fade_in_gain, fade_out_gain};

pub const SIZE: f32 = 9.0;
pub const SHAPE_DEAD_ZONE: f32 = 12.0;
pub const DRAG_SLOP: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    In,
    Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FadeDrag {
    pub edge: Edge,
    pub len: u64,
    pub shape: FadeShape,
}

impl FadeDrag {
    pub fn span(&self, frames: u64) -> Span {
        match self.edge {
            Edge::In => Span::between(0, self.len.min(frames)),
            Edge::Out => Span::between(frames.saturating_sub(self.len), frames),
        }
    }

    pub fn gain(&self, i: u64) -> f32 {
        match self.edge {
            Edge::In => fade_in_gain(self.shape, i, self.len),
            Edge::Out => fade_out_gain(self.shape, i, self.len),
        }
    }
}

pub fn drag(edge: Edge, frames: u64, frame: u64, dy: f32) -> FadeDrag {
    let frame = frame.min(frames);
    let len = match edge {
        Edge::In => frame,
        Edge::Out => frames - frame,
    };
    let shape = if dy < -SHAPE_DEAD_ZONE {
        FadeShape::Logarithmic
    } else if dy > SHAPE_DEAD_ZONE {
        FadeShape::SCurve
    } else {
        FadeShape::Linear
    };
    FadeDrag { edge, len, shape }
}

#[cfg(test)]
#[path = "handles_tests.rs"]
mod tests;
