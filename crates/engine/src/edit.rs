use crate::mix::layer;
use crate::overlap::Layout;
use crate::{Clip, Fade, PeakBuilder, Peaks, Resampler, SampleWriter, Session, Span, Track};
use std::fmt;
use std::io;
use std::sync::Arc;

const BLOCK: usize = 16_384;

#[derive(Clone)]
pub struct Clipboard {
    pub rate: u32,
    pub channels: usize,
    pub len: u64,
    pub tracks: Vec<Vec<Clip>>,
}

impl Clipboard {
    pub fn resample(&self, rate: u32) -> io::Result<Clipboard> {
        if rate == self.rate {
            return Ok(self.clone());
        }
        let len = Resampler::output_frames(self.rate, rate, self.len);
        let tracks = self
            .tracks
            .iter()
            .map(|clips| {
                if clips.is_empty() || len == 0 {
                    return Ok(Vec::new());
                }
                let source = render_resampled(clips, self.rate, rate, self.channels, self.len)?;
                Ok(vec![Clip::whole(Arc::new(source), 0)])
            })
            .collect::<io::Result<_>>()?;
        Ok(Clipboard { rate, channels: self.channels, len, tracks })
    }
}

fn render_resampled(clips: &[Clip], from: u32, to: u32, channels: usize, len: u64) -> io::Result<Peaks> {
    let track = Track { clips: clips.to_vec(), ..Track::new("") };
    let layout = Layout::of(&track.clips);
    let mut resampler = Resampler::new(from, to, channels)?;
    let mut writer = SampleWriter::new(to, channels)?;
    let mut builder = PeakBuilder::new(channels);
    let mut block = vec![0.0; BLOCK * channels];
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < len {
        let n = (len - pos).min(BLOCK as u64) as usize * channels;
        layer(&track, &layout, pos, &mut block[..n], channels, channels);
        out.clear();
        resampler.process(&block[..n], &mut out);
        writer.write_interleaved(&out)?;
        builder.push_interleaved(&out);
        pos += (n / channels) as u64;
    }
    out.clear();
    resampler.finish(&mut out);
    writer.write_interleaved(&out)?;
    builder.push_interleaved(&out);
    Ok(builder.finish(Arc::new(writer.finish()?)))
}

#[derive(Debug, Clone, PartialEq)]
pub enum EditError {
    RateMismatch { clipboard: u32, session: u32 },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::RateMismatch { clipboard, session } => {
                write!(f, "the copied audio is {clipboard} Hz and this file is {session} Hz")
            }
        }
    }
}

impl std::error::Error for EditError {}

impl Session {
    pub fn copy(&self, span: Span) -> Clipboard {
        let span = self.clamp(span);
        let tracks = self
            .tracks
            .iter()
            .map(|t| pieces(&t.clips, span.start, span.end).map(|c| Clip { at: c.at - span.start, ..c }).collect())
            .collect();
        Clipboard { rate: self.rate, channels: self.channels, len: span.len(), tracks }
    }

    pub fn delete(&mut self, span: Span) {
        let span = self.clamp(span);
        if span.is_empty() {
            return;
        }
        for track in &mut self.tracks {
            let clips = pieces(&track.clips, 0, span.start)
                .chain(pieces(&track.clips, span.end, u64::MAX).map(|c| Clip { at: c.at - span.len(), ..c }))
                .collect();
            track.clips = clips;
        }
        self.remove_marker_span(span);
    }

    pub fn cut(&mut self, span: Span) -> Clipboard {
        let clipboard = self.copy(span);
        self.delete(span);
        clipboard
    }

    pub fn paste(&mut self, target: Span, clipboard: &Clipboard) -> Result<Span, EditError> {
        if clipboard.rate != self.rate {
            return Err(EditError::RateMismatch { clipboard: clipboard.rate, session: self.rate });
        }
        let at = self.clamp(target).start;
        self.delete(target);
        let len = clipboard.len;
        if len == 0 {
            return Ok(Span::at(at));
        }
        for (i, track) in self.tracks.iter_mut().enumerate() {
            let mut clips: Vec<Clip> = pieces(&track.clips, 0, at).collect();
            pad(&mut clips, at);
            if let Some(inserted) = clipboard.tracks.get(i) {
                clips.extend(inserted.iter().map(|c| Clip { at: c.at + at, ..c.clone() }));
            }
            pad(&mut clips, at + len);
            clips.extend(pieces(&track.clips, at, u64::MAX).map(|c| Clip { at: c.at + len, ..c }));
            track.clips = clips;
        }
        self.insert_marker_span(at, len);
        Ok(Span { start: at, end: at + len })
    }

    pub fn silence(&mut self, span: Span) {
        let span = self.clamp(span);
        if span.is_empty() {
            return;
        }
        for track in &mut self.tracks {
            let mut clips: Vec<Clip> = pieces(&track.clips, 0, span.start).collect();
            pad(&mut clips, span.start);
            clips.push(Clip::silence(span.len(), span.start));
            clips.extend(pieces(&track.clips, span.end, u64::MAX));
            track.clips = clips;
        }
    }

    pub fn place(&mut self, track: usize, clip: Clip) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        if clip.len == 0 {
            return;
        }
        let end = clip.end();
        let mut clips: Vec<Clip> = pieces(&t.clips, 0, clip.at).collect();
        clips.push(clip);
        clips.extend(pieces(&t.clips, end, u64::MAX));
        t.clips = clips;
    }

    pub fn overwrite(&mut self, track: usize, clip: Clip) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        if clip.len > 0 {
            pad(&mut t.clips, clip.at);
        }
        self.place(track, clip);
    }

    fn remove_marker_span(&mut self, span: Span) {
        let removed = |x: u64| if x <= span.start { x } else { x.saturating_sub(span.len()).max(span.start) };
        self.markers.retain_mut(|m| {
            let point = m.len == 0;
            if point && span.start < m.at && m.at < span.end {
                return false;
            }
            let end = removed(m.at + m.len);
            m.at = removed(m.at);
            m.len = end - m.at;
            point || m.len > 0
        });
        self.sort_markers();
    }

    fn insert_marker_span(&mut self, at: u64, len: u64) {
        for m in &mut self.markers {
            if m.at >= at {
                m.at += len;
            } else if m.at + m.len > at {
                m.len += len;
            }
        }
    }

    fn clamp(&self, span: Span) -> Span {
        let frames = self.frames();
        Span::between(span.start.min(frames), span.end.min(frames))
    }
}

pub(crate) fn pieces(clips: &[Clip], from: u64, to: u64) -> impl Iterator<Item = Clip> + '_ {
    clips.iter().filter_map(move |c| {
        let a = c.at.max(from);
        let b = c.end().min(to);
        (a < b).then(|| Clip {
            source: c.source.clone(),
            offset: c.offset + (a - c.at),
            len: b - a,
            at: a,
            fade_in: skipped(c.fade_in, a - c.at),
            fade_out: skipped(c.fade_out, c.end() - b),
            gain: c.gain,
            volume: c.volume.clone(),
            pan: c.pan.clone(),
            z: c.z,
            head: c.head,
            tail: c.tail,
        })
    })
}

fn skipped(fade: Fade, frames: u64) -> Fade {
    let skip = fade.skip + frames;
    if skip < fade.len { Fade { skip, ..fade } } else { fade.emptied() }
}

pub(crate) fn pad(clips: &mut Vec<Clip>, to: u64) {
    let end = clips.last().map_or(0, Clip::end);
    if end < to {
        clips.push(Clip::silence(to - end, end));
    }
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
