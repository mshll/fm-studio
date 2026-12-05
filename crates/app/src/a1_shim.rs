use crate::app::State;
use std::sync::atomic::{AtomicI32, Ordering};

static LATENCY_MS: AtomicI32 = AtomicI32::new(0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencyReport {
    pub output_ms: Option<f64>,
    pub input_ms: Option<f64>,
    pub extra_ms: i32,
    pub total_ms: f64,
    pub last_take_ms: Option<f64>,
}

impl State {
    pub fn set_latency_ms(&mut self, ms: i32) {
        LATENCY_MS.store(ms.clamp(-1000, 1000), Ordering::Relaxed);
    }

    pub fn latency_report(&self) -> LatencyReport {
        let output_ms = self.player.as_ref().and_then(|p| p.output_latency()).map(|d| d.as_secs_f64() * 1000.0);
        let extra_ms = LATENCY_MS.load(Ordering::Relaxed);
        let total_ms = output_ms.unwrap_or(0.0) + f64::from(extra_ms);
        LatencyReport { output_ms, input_ms: None, extra_ms, total_ms, last_take_ms: None }
    }
}
