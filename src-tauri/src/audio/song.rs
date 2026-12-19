//! A song decoded on demand. Loading only demuxes: the compressed packets
//! stay in memory (about the file's size) and a short window of PCM is
//! decoded around the frames being read, so a long song costs no more
//! memory than its file. Reads that move forward continue the decoder;
//! a seek restarts it a few packets early. MP3's bit reservoir, IMDCT
//! overlap and synthesis filter, and Vorbis's window overlap, only reach
//! that far back, so the window holds the same samples as one decode from
//! the start (asserted against such a decode in `tests/audio.rs`).
//!
//! Packet lengths come from the container (gapless: encoder delay and
//! padding already trimmed). A packet that fails to decode, or decodes to
//! a different length, is padded with silence or cut to that length, so
//! every frame stays at its container time.

use std::cell::RefCell;

use symphonia::core::{
    audio::SampleBuffer,
    codecs::{CODEC_TYPE_NULL, Decoder},
    formats::Packet,
    units::TimeBase,
};

use super::Pcm;

/// Packets decoded and discarded before the first one a seek needs.
const WARMUP_PACKETS: usize = 8;
/// A seek starts the window this far before the frame read (reads look a
/// little backwards: the stretch's previous grain, the resampler's taps).
const BACK_SECONDS: f64 = 0.25;
/// Frames kept behind the latest read once the window grows past
/// `WINDOW_SECONDS`.
const KEEP_SECONDS: f64 = 1.0;
const WINDOW_SECONDS: f64 = 4.0;

pub struct SongAudio {
    pub sample_rate: u32,
    pub channels: usize,
    pub frames: usize,
    packets: Vec<Packet>,
    /// First frame of each packet, then the song's length.
    starts: Vec<usize>,
    window: RefCell<Window>,
}

struct Window {
    decoder: Box<dyn Decoder>,
    /// First frame held in `pcm`.
    first: usize,
    /// The next packet the decoder continues with.
    next: usize,
    pcm: Vec<[f32; 2]>,
}

impl SongAudio {
    /// Demux a compressed song (mp3/ogg-vorbis). `limit_seconds` refuses a
    /// longer song. Errors are user-presentable strings.
    pub fn open(mut bytes: Vec<u8>, limit_seconds: Option<u32>) -> Result<Self, String> {
        use symphonia::core::{formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint};

        bytes.drain(..id3v2_len(&bytes));
        let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
        let probed = symphonia::default::get_probe()
            .format(
                &Hint::new(),
                mss,
                &FormatOptions { enable_gapless: true, ..Default::default() },
                &MetadataOptions::default(),
            )
            .map_err(|e| format!("probe: {e}"))?;
        let mut format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or("no audio track")?
            .clone();
        let params = &track.codec_params;
        let sample_rate = params.sample_rate.filter(|&rate| rate > 0).ok_or("unknown sample rate")?;
        let channels = params.channels.map_or(0, |c| c.count());
        if channels == 0 {
            return Err("unknown channel layout".into());
        }
        if params.time_base.is_some_and(|base| base != TimeBase::new(1, sample_rate)) {
            return Err("unsupported time base".into());
        }
        let decoder = symphonia::default::get_codecs()
            .make(params, &Default::default())
            .map_err(|e| format!("decoder: {e}"))?;

        let limit = limit_seconds.map(|seconds| seconds as usize * sample_rate as usize);
        let mut packets = Vec::new();
        let mut starts = vec![0];
        let mut frames = 0usize;
        loop {
            let packet = match format.next_packet() {
                Ok(p) => p,
                // End of stream surfaces as EOF on the packet read.
                Err(symphonia::core::errors::Error::IoError(ref e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break
                }
                Err(e) => return Err(format!("packet: {e}")),
            };
            if packet.track_id() != track.id {
                continue;
            }
            frames += packet.dur as usize;
            if limit.is_some_and(|limit| frames > limit) {
                return Err(format!("audio longer than {} minutes", limit_seconds.unwrap_or(0) / 60));
            }
            packets.push(packet);
            starts.push(frames);
        }
        if frames == 0 {
            return Err("no audio decoded".to_string());
        }
        let window = Window { decoder, first: 0, next: 0, pcm: Vec::new() };
        Ok(Self { sample_rate, channels, frames, packets, starts, window: RefCell::new(window) })
    }

    pub fn stereo_at(&self, frame: usize) -> [f32; 2] {
        if frame >= self.frames {
            return [0.0; 2];
        }
        let mut window = self.window.borrow_mut();
        if let Some(&value) = frame.checked_sub(window.first).and_then(|i| window.pcm.get(i)) {
            return value;
        }
        self.fill(&mut window, frame);
        window.pcm[frame - window.first]
    }

    /// The packet holding `frame` (< `self.frames`).
    fn packet_of(&self, frame: usize) -> usize {
        self.starts.partition_point(|&start| start <= frame) - 1
    }

    /// Extend or restart the window so it holds `frame`.
    fn fill(&self, window: &mut Window, frame: usize) {
        let wanted = self.packet_of(frame);
        let end = window.first + window.pcm.len();
        // Forward reads close to the decoder continue it; anything else
        // (backwards, or further than a restart costs) seeks.
        if frame < end || wanted >= window.next + WARMUP_PACKETS {
            let from = self.packet_of(frame.saturating_sub(self.seconds(BACK_SECONDS)));
            window.decoder.reset();
            for packet in &self.packets[from.saturating_sub(WARMUP_PACKETS)..from] {
                let _ = window.decoder.decode(packet);
            }
            window.first = self.starts[from];
            window.next = from;
            window.pcm.clear();
        }
        while window.next <= wanted {
            self.decode(window);
        }
        if window.pcm.len() > self.seconds(WINDOW_SECONDS) {
            let keep_from = frame.saturating_sub(self.seconds(KEEP_SECONDS)).max(window.first);
            window.pcm.drain(..keep_from - window.first);
            window.first = keep_from;
        }
    }

    /// Decode the window's next packet onto its end, at its container length.
    fn decode(&self, window: &mut Window) {
        let index = window.next;
        let length = self.starts[index + 1] - self.starts[index];
        let target = window.pcm.len() + length;
        if let Ok(decoded) = window.decoder.decode(&self.packets[index]) {
            let spec = *decoded.spec();
            let channels = spec.channels.count();
            if channels == self.channels {
                let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                buf.copy_interleaved_ref(decoded);
                let stereo = buf.samples().chunks_exact(channels)
                    .map(|frame| [frame[0], frame[usize::from(channels > 1)]])
                    .take(length);
                window.pcm.extend(stereo);
            }
        }
        window.pcm.resize(target, [0.0; 2]);
        window.next += 1;
    }

    fn seconds(&self, seconds: f64) -> usize {
        (seconds * f64::from(self.sample_rate)) as usize
    }
}

/// Length of the ID3v2 tags at the start of `bytes`. symphonia reads them
/// as metadata and fails the whole probe on a malformed one (an empty tag
/// declaring size 0); the song needs none of it, so they are skipped.
fn id3v2_len(bytes: &[u8]) -> usize {
    let mut at = 0;
    while let Some(header) = bytes.get(at..at + 10) {
        // "ID3", version, revision, flags, then a 28-bit size in four
        // 7-bit bytes, not counting the header or the optional footer.
        if !header.starts_with(b"ID3") || header[3] == 0xFF || header[6..].iter().any(|&b| b >= 0x80) {
            break;
        }
        let size = header[6..].iter().fold(0usize, |size, &b| size << 7 | usize::from(b));
        let footer = if header[5] & 0x10 != 0 { 10 } else { 0 };
        at += 10 + size + footer;
    }
    at.min(bytes.len())
}

impl Pcm for SongAudio {
    fn sample_rate(&self) -> u32 { self.sample_rate }
    fn frames(&self) -> usize { self.frames }
    fn stereo_at(&self, frame: usize) -> [f32; 2] { SongAudio::stereo_at(self, frame) }
}
