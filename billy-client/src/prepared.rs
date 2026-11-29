use crate::container::{inspect_container, Container};
use rubato::{FftFixedIn, Resampler};
use shared_models::audio_wire::{BLOCK_BYTES, SAMPLE_RATE};
use std::{error::Error, fmt, fs::File, io::Seek, ops::Range, path::Path, time::Duration};
use symphonia::core::{
    audio::{AudioBufferRef, Channels, SampleBuffer},
    codecs::{
        CodecParameters, DecoderOptions, CODEC_TYPE_MP3, CODEC_TYPE_PCM_S16LE,
        CODEC_TYPE_PCM_S24LE, CODEC_TYPE_PCM_S32LE, CODEC_TYPE_PCM_U8,
    },
    errors::Error as DecodeError,
    formats::{FormatOptions, FormatReader, Packet},
    io::{MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
    probe::Hint,
};

#[derive(Debug)]
pub enum PreparationError {
    Io(std::io::Error),
    Invalid(&'static str),
    Decode(String),
    Allocation,
    FrameOverflow,
}

impl fmt::Display for PreparationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "audio input I/O: {e}"),
            Self::Invalid(e) => write!(f, "invalid audio: {e}"),
            Self::Decode(e) => write!(f, "native conversion: {e}"),
            Self::Allocation => f.write_str("prepared PCM allocation failed"),
            Self::FrameOverflow => f.write_str("prepared frame count exceeds nonzero u32"),
        }
    }
}
impl Error for PreparationError {}
impl From<std::io::Error> for PreparationError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<DecodeError> for PreparationError {
    fn from(e: DecodeError) -> Self {
        Self::Decode(e.to_string())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PrepareOptions {
    /// Finite amplitude gain in 0..=1, applied before ties-to-even quantization.
    pub gain: f64,
}
impl Default for PrepareOptions {
    fn default() -> Self {
        Self { gain: 0.125 }
    }
}

/// Immutable host-owned signed 16-bit LE, 16000 Hz mono PCM.
/// Stereo is averaged (L+R)/2 before bandlimited resampling; no normalization.
#[derive(Debug)]
pub struct PreparedAudio {
    pcm: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct AudioChunk<'a> {
    pub first_frame: u32,
    pub pcm: &'a [u8],
}

impl PreparedAudio {
    /// Takes ownership of already prepared PCM; no gain/conversion is applied.
    pub fn from_pcm(pcm: Vec<u8>) -> Result<Self, PreparationError> {
        if pcm.is_empty() || !pcm.len().is_multiple_of(2) {
            return Err(PreparationError::Invalid(
                "PCM must contain complete nonempty frames",
            ));
        }
        u32::try_from(pcm.len() / 2).map_err(|_| PreparationError::FrameOverflow)?;
        Ok(Self { pcm })
    }

    /// Decodes local MP3 or integer PCM WAV completely before any device request.
    /// MP3 gapless trimming is delegated to Symphonia only for tagged files.
    pub fn from_path(
        path: impl AsRef<Path>,
        options: PrepareOptions,
    ) -> Result<Self, PreparationError> {
        validate_gain(options.gain)?;
        let mut file = File::open(path)?;
        let container = inspect_container(&mut file)?;
        let mut format = probe_audio(file, &container)?;
        Self::from_pcm(decode_audio(format.as_mut(), &container, options.gain)?)
    }

    pub fn pcm(&self) -> &[u8] {
        &self.pcm
    }
    pub fn frames(&self) -> u32 {
        (self.pcm.len() / 2) as u32
    }
    pub fn duration(&self) -> Duration {
        Duration::from_secs_f64(self.frames() as f64 / SAMPLE_RATE as f64)
    }
    pub fn chunks(&self) -> impl Iterator<Item = AudioChunk<'_>> {
        self.pcm
            .chunks(BLOCK_BYTES)
            .enumerate()
            .map(|(i, pcm)| AudioChunk {
                first_frame: (i * BLOCK_BYTES / 2) as u32,
                pcm,
            })
    }

    /// A checked output-frame excerpt; allocates only the selected final PCM.
    pub fn excerpt(&self, range: Range<u32>) -> Result<Self, PreparationError> {
        if range.start >= range.end || range.end > self.frames() {
            return Err(PreparationError::Invalid(
                "excerpt outside prepared frame range",
            ));
        }
        let source = &self.pcm[range.start as usize * 2..range.end as usize * 2];
        let mut pcm = Vec::new();
        pcm.try_reserve_exact(source.len())
            .map_err(|_| PreparationError::Allocation)?;
        pcm.extend_from_slice(source);
        Self::from_pcm(pcm)
    }
}

fn validate_gain(gain: f64) -> Result<(), PreparationError> {
    if !gain.is_finite() || !(0.0..=1.0).contains(&gain) {
        return Err(PreparationError::Invalid("gain must be finite and 0..=1"));
    }
    Ok(())
}

fn probe_audio(
    mut file: File,
    container: &Container,
) -> Result<Box<dyn FormatReader>, PreparationError> {
    file.rewind()?;
    let source = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let options = FormatOptions {
        enable_gapless: matches!(container, Container::Mp3 { tagged: true, .. }),
        ..Default::default()
    };
    Ok(symphonia::default::get_probe()
        .format(&Hint::new(), source, &options, &MetadataOptions::default())?
        .format)
}

fn validate_track(params: &CodecParameters) -> Result<(u32, Channels), PreparationError> {
    if !matches!(
        params.codec,
        CODEC_TYPE_MP3
            | CODEC_TYPE_PCM_U8
            | CODEC_TYPE_PCM_S16LE
            | CODEC_TYPE_PCM_S24LE
            | CODEC_TYPE_PCM_S32LE
    ) {
        return Err(PreparationError::Invalid("requires MP3 or integer PCM WAV"));
    }
    let rate = params
        .sample_rate
        .ok_or(PreparationError::Invalid("missing sample rate"))?;
    if !(8000..=192000).contains(&rate) {
        return Err(PreparationError::Invalid(
            "sample rate must be 8000..=192000",
        ));
    }
    let channels = params
        .channels
        .ok_or(PreparationError::Invalid("missing channels"))?;
    if channels != Channels::FRONT_LEFT
        && channels != (Channels::FRONT_LEFT | Channels::FRONT_RIGHT)
    {
        return Err(PreparationError::Invalid(
            "requires mono or front-left/right stereo",
        ));
    }
    Ok((rate, channels))
}

fn decode_audio(
    format: &mut dyn FormatReader,
    container: &Container,
    gain: f64,
) -> Result<Vec<u8>, PreparationError> {
    let track = format
        .default_track()
        .ok_or(PreparationError::Invalid("no audio track"))?;
    let track_id = track.id;
    let params = track.codec_params.clone();
    let (rate, channels) = validate_track(&params)?;
    let expected_frames = match container {
        Container::Mp3 {
            frames,
            tagged: false,
        } => Some(*frames),
        _ => params.n_frames,
    };
    let mut decoder = symphonia::default::get_codecs().make(&params, &DecoderOptions::default())?;
    let mut converter = Converter::new(rate, gain)?;
    let mut buffer = None;
    while let Some(packet) = next_track_packet(format, track_id)? {
        let decoded = decoder.decode(&packet)?;
        if decoded.spec().rate != rate || decoded.spec().channels != channels {
            return Err(PreparationError::Invalid("midstream format change"));
        }
        // Symphonia's MP3 decoder already applies packet trim_start/trim_end.
        converter.push_decoded_samples(decoded, &mut buffer)?;
    }
    if expected_frames.is_some_and(|n| n != converter.input_frames) {
        return Err(PreparationError::Invalid(
            "decoded frame count disagrees with container",
        ));
    }
    if decoder.finalize().verify_ok == Some(false) {
        return Err(PreparationError::Invalid("decoder verification failed"));
    }
    converter.finish()
}

fn next_track_packet(
    format: &mut dyn FormatReader,
    track_id: u32,
) -> Result<Option<Packet>, PreparationError> {
    loop {
        match format.next_packet() {
            Ok(packet) if packet.track_id() == track_id => return Ok(Some(packet)),
            Ok(_) => {}
            Err(DecodeError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

// TODO: add incremental prepared sources only when an actual caller needs them.
struct Converter {
    rate: u32,
    gain: f64,
    input_frames: u64,
    pending: Vec<f64>,
    resampler: Option<FftFixedIn<f64>>,
    output: Vec<Vec<f64>>,
    skip: usize,
    pcm: Vec<u8>,
}

impl Converter {
    fn new(rate: u32, gain: f64) -> Result<Self, PreparationError> {
        let resampler = if rate == SAMPLE_RATE {
            None
        } else {
            Some(
                FftFixedIn::new(rate as usize, SAMPLE_RATE as usize, 2048, 2, 1)
                    .map_err(|e| PreparationError::Decode(e.to_string()))?,
            )
        };
        let skip = resampler.as_ref().map_or(0, Resampler::output_delay);
        let output = resampler
            .as_ref()
            .map_or_else(Vec::new, |r| r.output_buffer_allocate(true));
        let mut pending = Vec::new();
        pending
            .try_reserve_exact(2048)
            .map_err(|_| PreparationError::Allocation)?;
        Ok(Self {
            rate,
            gain,
            input_frames: 0,
            pending,
            resampler,
            output,
            skip,
            pcm: Vec::new(),
        })
    }

    fn push_decoded_samples(
        &mut self,
        decoded: AudioBufferRef<'_>,
        buffer: &mut Option<SampleBuffer<f64>>,
    ) -> Result<(), PreparationError> {
        let channels = decoded.spec().channels.count();
        let buffer = buffer
            .get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, *decoded.spec()));
        if buffer.capacity() < decoded.capacity() * channels {
            *buffer = SampleBuffer::new(decoded.capacity() as u64, *decoded.spec());
        }
        buffer.copy_interleaved_ref(decoded);
        for frame in buffer.samples().chunks_exact(channels) {
            self.push(frame.iter().sum::<f64>() / channels as f64)?;
        }
        Ok(())
    }

    fn push(&mut self, sample: f64) -> Result<(), PreparationError> {
        if !sample.is_finite() {
            return Err(PreparationError::Invalid("nonfinite decoded sample"));
        }
        self.input_frames = self
            .input_frames
            .checked_add(1)
            .ok_or(PreparationError::FrameOverflow)?;
        if output_count(self.input_frames, self.rate)? > u32::MAX as u64 {
            return Err(PreparationError::FrameOverflow);
        }
        if self.resampler.is_none() {
            append_sample(&mut self.pcm, sample, self.gain)?;
        } else {
            self.pending.push(sample);
            if self.pending.len() == 2048 {
                self.resample_pending()?;
            }
        }
        Ok(())
    }

    fn resample_pending(&mut self) -> Result<(), PreparationError> {
        let r = self.resampler.as_mut().unwrap();
        let (_, produced) = r
            .process_into_buffer(&[self.pending.as_slice()], &mut self.output, None)
            .map_err(|e| PreparationError::Decode(e.to_string()))?;
        let skip = self.skip.min(produced);
        self.skip -= skip;
        // Retain no zero-padded excess, including on the final partial block.
        let target = output_count(self.input_frames, self.rate)? as usize;
        let keep = (produced - skip).min(target.saturating_sub(self.pcm.len() / 2));
        for &sample in &self.output[0][skip..skip + keep] {
            append_sample(&mut self.pcm, sample, self.gain)?;
        }
        self.pending.clear();
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<u8>, PreparationError> {
        if self.input_frames == 0 {
            return Err(PreparationError::Invalid("empty decoded output"));
        }
        self.flush_resampler_tail()?;
        Ok(self.pcm)
    }

    fn resample_padded_block(&mut self) -> Result<(), PreparationError> {
        let frames = self.resampler.as_ref().unwrap().input_frames_next();
        self.pending.resize(frames, 0.0);
        self.resample_pending()
    }

    fn flush_resampler_tail(&mut self) -> Result<(), PreparationError> {
        let target = output_count(self.input_frames, self.rate)? as usize;
        if self.resampler.is_none() {
            return Ok(());
        }
        if !self.pending.is_empty() {
            self.resample_padded_block()?;
        }
        // Flush delayed real samples using zero input; discard output beyond exact source extent.
        let resampler = self.resampler.as_ref().unwrap();
        // FFT subchunk size depends on the rate GCD. Coprime WAV rates can
        // need many zero-input calls before producing even the first block.
        let needed =
            self.skip + target.saturating_sub(self.pcm.len() / 2) + resampler.output_frames_max();
        let mut remaining = (needed as u64 * self.rate as u64)
            .div_ceil(SAMPLE_RATE as u64 * resampler.input_frames_next() as u64)
            as usize
            + 2;
        while self.pcm.len() / 2 < target {
            if remaining == 0 {
                return Err(PreparationError::Invalid("resampler tail made no progress"));
            }
            remaining -= 1;
            self.resample_padded_block()?;
        }
        Ok(())
    }
}

fn output_count(input: u64, rate: u32) -> Result<u64, PreparationError> {
    // Ceil: retain every output sample whose starting time lies in the decoded source extent.
    Ok(input
        .checked_mul(SAMPLE_RATE as u64)
        .ok_or(PreparationError::FrameOverflow)?
        .div_ceil(rate as u64))
}

fn append_sample(pcm: &mut Vec<u8>, sample: f64, gain: f64) -> Result<(), PreparationError> {
    if !sample.is_finite() {
        return Err(PreparationError::Invalid("nonfinite resampled sample"));
    }
    pcm.try_reserve(2)
        .map_err(|_| PreparationError::Allocation)?;
    let value = (sample * 32768.0 * gain)
        .round_ties_even()
        .clamp(-32768.0, 32767.0) as i16;
    pcm.extend_from_slice(&value.to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Source(std::path::PathBuf);
    impl Source {
        fn new(bytes: &[u8], extension: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::current_dir()
                .unwrap()
                .join("target/preparation-tests");
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!(
                "{}-{}.{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
                extension
            ));
            std::fs::write(&path, bytes).unwrap();
            Self(path)
        }
        fn prepare(&self, gain: f64) -> Result<PreparedAudio, PreparationError> {
            PreparedAudio::from_path(&self.0, PrepareOptions { gain })
        }
    }
    impl Drop for Source {
        fn drop(&mut self) {
            std::fs::remove_file(&self.0).unwrap();
        }
    }
    fn wav(rate: u32, channels: u16, pcm: &[i16]) -> Vec<u8> {
        let bytes = pcm.len() as u32 * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&bytes.to_le_bytes());
        for sample in pcm {
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out
    }
    fn samples(audio: &PreparedAudio) -> Vec<i16> {
        audio
            .pcm()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect()
    }

    #[test]
    fn baseline_gain_matches_python_ties_even_and_stereo_average() {
        let source = Source::new(&wav(16000, 1, &[-32768, -12, -4, 0, 4, 12, 32767]), "wav");
        assert_eq!(
            samples(&source.prepare(0.125).unwrap()),
            [-4096, -2, 0, 0, 0, 2, 4096]
        );
        assert_eq!(
            samples(&source.prepare(1.0).unwrap()),
            [-32768, -12, -4, 0, 4, 12, 32767]
        );
        let stereo = Source::new(
            &wav(16000, 2, &[1000, -1000, 1000, 3000, -32768, -32768]),
            "wav",
        );
        assert_eq!(samples(&stereo.prepare(1.0).unwrap()), [0, 2000, -32768]);
        for gain in [f64::NAN, f64::INFINITY, -0.1, 1.01] {
            assert!(source.prepare(gain).is_err());
        }
    }

    #[test]
    fn resampler_retains_exact_partial_tail_and_has_no_leading_delay() {
        for rate in [8000, 44100, 48000] {
            for count in [1, 100, 2047, 2048, 2049, 4411] {
                let mut input = vec![0i16; count];
                input[0] = 16000;
                input[count - 1] = 16000;
                let source = Source::new(&wav(rate, 1, &input), "wav");
                let output = source.prepare(1.0).unwrap();
                assert_eq!(
                    output.frames() as u64,
                    (count as u64 * 16000).div_ceil(rate as u64)
                );
                let data = samples(&output);
                assert!(data[0].abs() > 1000, "leading delay at {rate}, {count}");
                assert!(
                    data[data.len() - 1].abs() > 100,
                    "lost tail at {rate}, {count}"
                );
            }
        }
    }

    #[test]
    fn bandlimited_downsampling_suppresses_out_of_band_tone() {
        fn rms(hz: f64) -> f64 {
            let input: Vec<i16> = (0..48000)
                .map(|i| (12000.0 * (i as f64 * hz * std::f64::consts::TAU / 48000.0).sin()) as i16)
                .collect();
            let audio = Source::new(&wav(48000, 1, &input), "wav")
                .prepare(1.0)
                .unwrap();
            let values = samples(&audio);
            (values[1000..15000]
                .iter()
                .map(|&v| (v as f64).powi(2))
                .sum::<f64>()
                / 14000.0)
                .sqrt()
        }

        assert!(rms(1000.0) > 7000.0);
        assert!(rms(12000.0) < 100.0);
    }

    #[test]
    fn coprime_wav_rate_flushes_fft_subchunks_without_counting_padding() {
        let source = Source::new(&wav(44101, 1, &vec![1000; 2049]), "wav");
        let output = source.prepare(1.0).unwrap();
        assert_eq!(output.frames() as u64, (2049u64 * 16000).div_ceil(44101));
        assert!(samples(&output)[100..600]
            .iter()
            .all(|&sample| (sample - 1000).abs() < 10));
    }

    #[test]
    fn malformed_empty_truncated_and_unsupported_sources_fail() {
        assert!(Source::new(b"not a wav or mp3", "wav")
            .prepare(1.0)
            .is_err());
        assert!(Source::new(&wav(16000, 1, &[]), "wav")
            .prepare(1.0)
            .is_err());
        let mut truncated = wav(16000, 1, &[1, 2, 3]);
        truncated.pop();
        assert!(Source::new(&truncated, "wav").prepare(1.0).is_err());
        assert!(Source::new(&wav(16000, 3, &[1, 2, 3]), "wav")
            .prepare(1.0)
            .is_err());
        assert!(Source::new(&wav(0, 1, &[1]), "wav").prepare(1.0).is_err());
        assert!(matches!(
            output_count(u64::MAX, 8000),
            Err(PreparationError::FrameOverflow)
        ));
    }

    #[test]
    fn synthetic_mp3_null_granules_decode_and_truncation_is_rejected() {
        // MPEG-1 Layer III 128 kb/s 44100 stereo: zero side information encodes
        // empty granules. This is generated silence, not copied recorded media.
        let mut mp3 = Vec::new();
        for _ in 0..20 {
            mp3.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
            mp3.extend_from_slice(&[0; 413]);
        }
        let audio = Source::new(&mp3, "mp3").prepare(1.0).unwrap();
        assert_eq!(
            audio.frames() as u64,
            (20u64 * 1152 * 16000).div_ceil(44100)
        );
        assert!(audio.pcm().iter().all(|&v| v == 0));
        mp3.pop();
        assert!(Source::new(&mp3, "mp3").prepare(1.0).is_err());
    }

    #[test]
    fn synthetic_mp3_gapless_trim_is_applied_once_and_bad_metadata_fails() {
        let mut first = vec![0; 417];
        first[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        first[36..40].copy_from_slice(b"Info");
        first[40..44].copy_from_slice(&1u32.to_be_bytes());
        first[44..48].copy_from_slice(&20u32.to_be_bytes());
        first[48..57].copy_from_slice(b"Lavf-test");
        let trim = ((100u32 << 12) | 700).to_be_bytes();
        first[69..72].copy_from_slice(&trim[1..]);
        let mut mp3 = first.clone();
        for _ in 0..20 {
            mp3.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
            mp3.extend_from_slice(&[0; 413]);
        }
        let audio = Source::new(&mp3, "mp3").prepare(1.0).unwrap();
        assert_eq!(
            audio.frames() as u64,
            ((20u64 * 1152 - 800) * 16000).div_ceil(44100)
        );
        first[44..48].copy_from_slice(&0u32.to_be_bytes());
        assert!(Source::new(&first, "mp3").prepare(1.0).is_err());
        first[44..48].copy_from_slice(&1u32.to_be_bytes());
        first[69..72].copy_from_slice(&[0xff, 0xff, 0xff]);
        assert!(Source::new(&first, "mp3").prepare(1.0).is_err());
    }

    #[test]
    fn borrowed_chunks_and_checked_excerpt() {
        for frames in [1, 4096, 4097, 8192] {
            let audio = PreparedAudio::from_pcm(vec![0; frames * 2]).unwrap();
            let chunks: Vec<_> = audio.chunks().collect();
            assert_eq!(
                chunks.iter().map(|c| c.pcm.len()).sum::<usize>(),
                frames * 2
            );
            assert!(chunks[..chunks.len() - 1]
                .iter()
                .all(|c| c.pcm.len() == BLOCK_BYTES));
            assert_eq!(chunks[0].pcm.as_ptr(), audio.pcm().as_ptr());
            assert_eq!(audio.excerpt(0..1).unwrap().frames(), 1);
            assert!(audio.excerpt(0..0).is_err());
            assert!(audio.excerpt(0..audio.frames() + 1).is_err());
        }
        assert!(PreparedAudio::from_pcm(vec![]).is_err());
        assert!(PreparedAudio::from_pcm(vec![0]).is_err());
    }
}
