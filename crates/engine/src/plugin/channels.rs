use crate::Planar;

pub(super) fn feed(host: &Planar, start: usize, frames: usize, plugin: &mut [Vec<f32>]) {
    let range = start..start + frames;
    match (host.channels(), plugin) {
        (_, []) => {}
        (2, [mono]) => {
            let (left, right) = (&host.channel(0)[range.clone()], &host.channel(1)[range]);
            for (out, (l, r)) in mono[..frames].iter_mut().zip(left.iter().zip(right)) {
                *out = (l + r) * 0.5;
            }
        }
        (channels, buffers) => {
            let last = channels - 1;
            for (c, buffer) in buffers.iter_mut().enumerate() {
                buffer[..frames].copy_from_slice(&host.channel(c.min(last))[range.clone()]);
            }
        }
    }
}

pub(super) fn drain(plugin: &[Vec<f32>], frames: usize, host: &mut Planar, start: usize) {
    let range = start..start + frames;
    match (host.channels(), plugin) {
        (_, []) => {}
        (1, [left, right, ..]) => {
            for (out, (l, r)) in host.channel_mut(0)[range].iter_mut().zip(left.iter().zip(right)) {
                *out = (l + r) * 0.5;
            }
        }
        (channels, buffers) => {
            let last = buffers.len() - 1;
            for c in 0..channels {
                host.channel_mut(c)[range.clone()].copy_from_slice(&buffers[c.min(last)][..frames]);
            }
        }
    }
}

#[cfg(test)]
#[path = "channels_tests.rs"]
mod tests;
