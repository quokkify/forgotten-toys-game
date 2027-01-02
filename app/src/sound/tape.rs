//! The music for Kira, unpacked bit by bit while it plays: the whole of it would take 32 MB.

use std::io::Cursor;

use anyhow::{Context, ensure};
use kira::Frame;
use kira::sound::streaming::Decoder;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoder;
use symphonia::core::formats::{FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;

/// Kira 0.12.6 has such a decoder, but it does not reset it on the way back to the beginning. That puts
/// 128 frames of something else between the rounds, and one should go into the next without a seam.
pub(super) struct Tape {
    file: &'static [u8],
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    sample_rate: u32,
    frames: usize,
}

impl Tape {
    /// `file` has two channels.
    pub fn new(file: &'static [u8]) -> anyhow::Result<Self> {
        let source = MediaSourceStream::new(Box::new(Cursor::new(file)), Default::default());
        let probe = symphonia::default::get_probe();
        let reader = probe.probe(
            &Default::default(),
            source,
            Default::default(),
            Default::default(),
        )?;
        let track = reader.default_track(TrackType::Audio).context("no track")?;
        let Some(CodecParameters::Audio(format)) = &track.codec_params else {
            anyhow::bail!("the track is of no known format");
        };
        let channels = format.channels.as_ref().map(|channels| channels.count());
        ensure!(channels == Some(2), "{channels:?} channels");
        let codecs = symphonia::default::get_codecs();
        Ok(Self {
            file,
            decoder: codecs.make_audio_decoder(format, &Default::default())?,
            sample_rate: format.sample_rate.context("no sample rate")?,
            frames: track.num_frames.context("no length")?.try_into()?,
            reader,
        })
    }
}

impl Decoder for Tape {
    type Error = anyhow::Error;

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn num_frames(&self) -> usize {
        self.frames
    }

    fn decode(&mut self) -> anyhow::Result<Vec<Frame>> {
        // Kira never asks for more than `num_frames`.
        let packet = self.reader.next_packet()?.context("it ends too early")?;
        let mut samples = Vec::<f32>::new();
        let decoded = self.decoder.decode(&packet)?;
        decoded.copy_to_vec_interleaved(&mut samples);
        let (frames, _) = samples.as_chunks();
        Ok(frames
            .iter()
            .map(|&[left, right]| Frame::new(left, right))
            .collect())
    }

    /// Always to the beginning, and Kira goes on from there. It only asks for the beginning anyway.
    fn seek(&mut self, _: usize) -> anyhow::Result<usize> {
        *self = Self::new(self.file)?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::native::RECORDING;

    /// As it was approved, and at the end of a round the next one goes on at once: neither a frame too
    /// many nor one too few.
    #[test]
    fn every_round_is_the_whole_recording() {
        let mut tape = Tape::new(RECORDING).unwrap();
        assert_eq!(
            (tape.sample_rate(), tape.num_frames()),
            (24_000, 168 * 24_000)
        );
        let mut round = || {
            assert_eq!(tape.seek(0).unwrap(), 0);
            let mut frames = Vec::new();
            while frames.len() < tape.num_frames() {
                frames.extend(tape.decode().unwrap());
            }
            assert!(tape.decode().is_err(), "nothing comes after the end");
            frames
        };
        let first = round();
        assert_eq!(first.len(), 168 * 24_000);
        let peak = first
            .iter()
            .map(|frame| frame.left.abs().max(frame.right.abs()));
        let peak = peak.fold(0.0, f32::max);
        assert!((0.58..0.59).contains(&peak), "{peak}");
        assert!(first.iter().any(|frame| frame.left != frame.right));
        assert!(round() == first, "the second round is another one");
    }
}
