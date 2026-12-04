#[derive(Debug, Clone, PartialEq)]
pub struct AudioData {
    pub rate: u32,
    pub channels: Vec<Vec<f32>>,
}

impl AudioData {
    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate)
    }

    pub fn sample(&self, channel: usize, frame: usize) -> f32 {
        let ch = &self.channels[channel.min(self.channels.len() - 1)];
        ch.get(frame).copied().unwrap_or(0.0)
    }
}
