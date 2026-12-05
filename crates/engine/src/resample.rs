use crate::{AudioData, PeakBuilder, Peaks, SampleWriter};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler as _};
use std::io;
use std::sync::Arc;

const CHUNK: usize = 1024;
const BLOCK: usize = 16_384;

pub struct Resampler {
    inner: Fft<f32>,
    from: u32,
    to: u32,
    channels: usize,
    pending: Vec<f32>,
    scratch: Vec<f32>,
    delay: usize,
    consumed: u64,
    produced: u64,
}

impl Resampler {
    pub fn new(from: u32, to: u32, channels: usize) -> io::Result<Resampler> {
        if from == 0 || to == 0 || channels == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a resampler needs a rate and a channel"));
        }
        let inner = Fft::<f32>::new(from as usize, to as usize, CHUNK, channels, FixedSync::Input)
            .map_err(io::Error::other)?;
        let delay = inner.output_delay();
        let scratch = vec![0.0; inner.output_frames_max() * channels];
        Ok(Resampler {
            inner,
            from,
            to,
            channels,
            pending: Vec::with_capacity(CHUNK * channels),
            scratch,
            delay,
            consumed: 0,
            produced: 0,
        })
    }

    pub fn output_frames(from: u32, to: u32, frames: u64) -> u64 {
        ((u128::from(frames) * u128::from(to) + u128::from(from) / 2) / u128::from(from.max(1))) as u64
    }

    pub fn process(&mut self, interleaved: &[f32], out: &mut Vec<f32>) {
        let usable = interleaved.len() - interleaved.len() % self.channels;
        self.consumed += (usable / self.channels) as u64;
        let mut rest = &interleaved[..usable];
        while !rest.is_empty() {
            let want = self.inner.input_frames_next() * self.channels - self.pending.len();
            let take = want.min(rest.len());
            self.pending.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.pending.len() == self.inner.input_frames_next() * self.channels {
                self.run(None, out);
            }
        }
    }

    pub fn finish(&mut self, out: &mut Vec<f32>) {
        let target = Resampler::output_frames(self.from, self.to, self.consumed);
        while self.produced < target {
            let partial = self.pending.len() / self.channels;
            self.pending.resize(self.inner.input_frames_next() * self.channels, 0.0);
            if !self.run(Some(partial), out) {
                out.resize(out.len() + (target - self.produced) as usize * self.channels, 0.0);
                self.produced = target;
            }
        }
        let excess = (self.produced - target) as usize * self.channels;
        out.truncate(out.len() - excess.min(out.len()));
        self.produced = target;
    }

    fn run(&mut self, partial: Option<usize>, out: &mut Vec<f32>) -> bool {
        let frames_in = self.pending.len() / self.channels;
        let frames_out = self.scratch.len() / self.channels;
        let indexing = Indexing { input_offset: 0, output_offset: 0, partial_len: partial, active_channels_mask: None };
        let result = InterleavedSlice::new(&self.pending, self.channels, frames_in)
            .map_err(io::Error::other)
            .and_then(|input| {
                let mut output = InterleavedSlice::new_mut(&mut self.scratch, self.channels, frames_out)
                    .map_err(io::Error::other)?;
                self.inner.process_into_buffer(&input, &mut output, Some(&indexing)).map_err(io::Error::other)
            });
        self.pending.clear();
        let written = match result {
            Ok((_, written)) => written,
            Err(e) => {
                log::warn!("resampler: {e}");
                return false;
            }
        };
        let skip = self.delay.min(written);
        self.delay -= skip;
        out.extend_from_slice(&self.scratch[skip * self.channels..written * self.channels]);
        self.produced += (written - skip) as u64;
        true
    }
}

pub fn resample(peaks: &Arc<Peaks>, rate: u32) -> io::Result<Arc<Peaks>> {
    let data = peaks.data();
    if data.rate == rate {
        return Ok(peaks.clone());
    }
    let channels = data.channels.len();
    let frames = data.frames();
    let mut resampler = Resampler::new(data.rate, rate, channels)?;
    let mut writer = SampleWriter::new(rate, channels)?;
    let mut builder = PeakBuilder::new(channels);
    let mut interleaved = vec![0.0; BLOCK * channels];
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < frames {
        let n = (frames - pos).min(BLOCK);
        for (i, frame) in interleaved[..n * channels].chunks_exact_mut(channels).enumerate() {
            for (c, v) in frame.iter_mut().enumerate() {
                *v = data.channels[c][pos + i];
            }
        }
        out.clear();
        resampler.process(&interleaved[..n * channels], &mut out);
        writer.write_interleaved(&out)?;
        builder.push_interleaved(&out);
        pos += n;
    }
    out.clear();
    resampler.finish(&mut out);
    writer.write_interleaved(&out)?;
    builder.push_interleaved(&out);
    let resampled = AudioData { origin: data.origin.clone(), ..writer.finish()? };
    Ok(Arc::new(builder.finish(Arc::new(resampled))))
}

#[cfg(test)]
#[path = "resample_tests.rs"]
mod tests;
