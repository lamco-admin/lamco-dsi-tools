//! The marker: A short sound that can be found in a stream exactly.
//!
//! Timing audio from playing to hearing needs a sound whose place in the
//! samples can be computed and not guessed. A tone has no such place: Any
//! period of it looks like the next. The marker is a maximum length sequence,
//! the output of an 11-bit shift register with the feedback polynomial
//! x^11 + x^2 + 1, which runs through all 2047 of its non-zero states before
//! it repeats. Each of its 2047 bits becomes one chip, +1 or -1, held for two
//! samples, so the marker is 4094 samples: 85.3 ms at 48 kHz. The choice has
//! four reasons.
//!
//! - It is made with integer arithmetic alone, so the driver that plays it
//!   and the watcher that listens for it compute the same samples, bit for
//!   bit, and neither has to hold the other's file.
//! - Its correlation with itself has one peak: At the right offset it is the
//!   whole energy, one sample to either side it is half, and everywhere else
//!   it is a few percent. An offset is therefore one sample, not a range.
//! - Its energy is spread over the whole band, so at a given level it is a
//!   faint hiss and not a tone, and it can be found below other sound: The
//!   sum over 4094 samples lifts it 36 dB above uncorrelated content.
//! - Holding each chip for two samples keeps most of its energy below a
//!   quarter of the sample rate, so a converter in the path does not remove
//!   it.
//!
//! The detector is a normalized correlation: The sum of the products of the
//! last 4094 samples with the marker, divided by the root of the two
//! energies. It is 1 for the marker alone at any volume, since the scale
//! cancels, and it falls as other sound is mixed in. A window counts as the
//! marker at [`THRESHOLD`] or above, and the offset reported is the best one
//! within one marker's length of the first that did.
//!
//! The marker is defined at 48 kHz. Nothing here resamples: A stream of
//! another rate is refused, with the reason, and no detection is attempted on
//! it. A graph that runs at another rate converts on both sides of the
//! stream, and what arrives is then no longer the marker sample for sample;
//! the score says how much of it is left.
//!
//! This is the pure half: Samples in, offsets out. The clients that play and
//! hear it are `transport::audio_stream`.

/// The sample rate the marker is defined at, in Hz.
pub(crate) const RATE: u32 = 48_000;

/// The register's length in bits, and so the sequence's: 2^11 - 1 chips.
const REGISTER_BITS: u32 = 11;
const CHIPS: usize = (1 << REGISTER_BITS) - 1;

/// How many samples each chip is held for.
const SAMPLES_PER_CHIP: usize = 2;

/// The marker's length in frames.
pub(crate) const FRAMES: usize = CHIPS * SAMPLES_PER_CHIP;

/// What a capture calls the marker, so that a reader knows which one a
/// record is about if another is ever added.
pub(crate) const NAME: &str = "mls-11x2";

/// The normalized correlation at or above which a window is the marker.
///
/// Uncorrelated sound scores about 0.02 against the marker (one over the root
/// of the number of chips), so 0.25 is more than ten times what chance gives.
/// It is reached when the marker carries at least a fifteenth of the power in
/// its window: The marker is found up to 12 dB below whatever else plays.
pub(crate) const THRESHOLD: f64 = 0.25;

/// The quietest and the loudest level the marker may be played at, in dB
/// relative to full scale.
pub(crate) const LEVEL_RANGE_DBFS: (f64, f64) = (-90.0, 0.0);

/// The level the marker is played at when none is asked for: A hundredth of
/// full scale, which is faint at an ordinary listening volume.
pub(crate) const DEFAULT_LEVEL_DBFS: f64 = -40.0;

/// The sequence, as chips of +1 and -1.
///
/// The register holds the next eleven bits of the sequence. Each step puts
/// out the oldest and feeds back the sum of it and the bit two places on,
/// which is the recurrence the polynomial x^11 + x^2 + 1 stands for.
fn chips() -> Vec<f32> {
    let mut register: u16 = 1;
    (0..CHIPS)
        .map(|_| {
            let out = register & 1;
            let feedback = (register ^ (register >> 2)) & 1;
            register = (register >> 1) | (feedback << (REGISTER_BITS - 1));
            if out == 1 { 1.0 } else { -1.0 }
        })
        .collect()
}

/// The marker at full scale: Every sample is +1 or -1.
pub(crate) fn reference() -> Vec<f32> {
    chips()
        .into_iter()
        .flat_map(|chip| [chip; SAMPLES_PER_CHIP])
        .collect()
}

/// The amplitude a level in dB relative to full scale stands for.
pub(crate) fn amplitude_of(level_dbfs: f64) -> f64 {
    10f64.powf(level_dbfs / 20.0)
}

/// The marker's samples at a level.
pub(crate) fn samples(level_dbfs: f64) -> Vec<f32> {
    let amplitude = amplitude_of(level_dbfs) as f32;
    reference()
        .into_iter()
        .map(|sample| sample * amplitude)
        .collect()
}

/// Why a level is not one the marker is played at.
pub(crate) fn level_refused(level_dbfs: f64) -> Option<String> {
    let (quietest, loudest) = LEVEL_RANGE_DBFS;
    (!(quietest..=loudest).contains(&level_dbfs)).then(|| {
        format!(
            "--level {level_dbfs} is outside {quietest} to {loudest} dBFS: 0 is full scale, and \
             below {quietest} the marker is under the last bit of 16-bit sound"
        )
    })
}

/// When the markers of one run are played, in frames of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Schedule {
    /// Silence before the first marker, which lets the stream start.
    pub lead_frames: u64,
    /// From the start of one marker to the start of the next.
    pub interval_frames: u64,
    pub repeat: u32,
    /// Silence after the last marker, which lets it leave the graph.
    pub tail_frames: u64,
}

impl Schedule {
    /// The shortest interval: Two markers' length, so that the watcher's
    /// search for the best offset of one never reaches the next.
    pub(crate) const SHORTEST_INTERVAL_FRAMES: u64 = 2 * FRAMES as u64;

    /// The frame marker `index` is due at. It begins with the first buffer
    /// that starts there or later.
    fn due(&self, index: u32) -> u64 {
        self.lead_frames + u64::from(index) * self.interval_frames
    }

    /// The frames the whole run is at least, when every marker begins where
    /// it is due.
    pub(crate) fn frames(&self) -> u64 {
        self.due(self.repeat.saturating_sub(1)) + FRAMES as u64 + self.tail_frames
    }
}

/// The part of one marker that one buffer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MarkerPart {
    /// Which marker of the run, from zero.
    pub index: u32,
    /// The marker's first frame, counted in the stream's frames from zero.
    pub first_frame: u64,
    /// Where in the marker this part begins. Zero for the part that holds
    /// the marker's first frame.
    pub marker_frame: u64,
    /// Where in the buffer this part begins.
    pub offset_in_buffer: u64,
    pub frames: u64,
}

/// What is played, one buffer at a time: Silence, with each marker where the
/// schedule puts it.
///
/// A marker always begins on the first frame of a buffer. The time its first
/// sample was handed to the graph is then the time that buffer was, with no
/// offset inside the buffer to account for.
#[derive(Debug, Clone)]
pub(crate) struct Playhead {
    schedule: Schedule,
    samples: Vec<f32>,
    /// Frames written so far.
    written: u64,
    /// The next marker to begin.
    next: u32,
    /// The marker being written: Its index, its first frame, and how many of
    /// its frames are written.
    current: Option<(u32, u64, usize)>,
    /// The frame the last marker ended at, once it has.
    last_ended: Option<u64>,
}

/// Bytes of one F32 sample.
pub(crate) const BYTES_PER_SAMPLE: usize = 4;

impl Playhead {
    pub(crate) fn new(schedule: Schedule, level_dbfs: f64) -> Self {
        Self {
            schedule,
            samples: samples(level_dbfs),
            written: 0,
            next: 0,
            current: None,
            last_ended: None,
        }
    }

    /// Frames written so far, which is the stream frame the next buffer
    /// starts at.
    pub(crate) fn written(&self) -> u64 {
        self.written
    }

    /// Fill one buffer of mono F32 little-endian samples, whole, and say
    /// which part of a marker it holds, when it holds one. A buffer holds at
    /// most the end of one marker or the beginning of one, since a marker
    /// begins only with a buffer and the next is due at least two markers'
    /// length on.
    pub(crate) fn fill(&mut self, out: &mut [u8]) -> Option<MarkerPart> {
        let frames = out.len() / BYTES_PER_SAMPLE;
        if self.current.is_none()
            && self.next < self.schedule.repeat
            && self.written >= self.schedule.due(self.next)
        {
            self.current = Some((self.next, self.written, 0));
            self.next += 1;
        }
        let part = self.current.map(|(index, first_frame, done)| {
            let take = (self.samples.len() - done).min(frames);
            for (slot, sample) in out
                .as_chunks_mut::<BYTES_PER_SAMPLE>()
                .0
                .iter_mut()
                .zip(&self.samples[done..done + take])
            {
                *slot = sample.to_le_bytes();
            }
            MarkerPart {
                index,
                first_frame,
                marker_frame: done as u64,
                offset_in_buffer: 0,
                frames: take as u64,
            }
        });
        let marked = part.map_or(0, |part| part.frames as usize);
        out[marked * BYTES_PER_SAMPLE..frames * BYTES_PER_SAMPLE].fill(0);
        if let Some((index, first_frame, done)) = self.current {
            self.current = if done + marked == self.samples.len() {
                if index + 1 == self.schedule.repeat {
                    self.last_ended = Some(self.written + marked as u64);
                }
                None
            } else {
                Some((index, first_frame, done + marked))
            };
        }
        self.written += frames as u64;
        part
    }

    /// Whether every marker has been written and the silence after the last
    /// has too.
    pub(crate) fn done(&self) -> bool {
        self.last_ended
            .is_some_and(|ended| self.written >= ended + self.schedule.tail_frames)
    }
}

/// One marker found in a stream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Detection {
    /// The marker's first frame, counted in the stream's frames from zero.
    pub first_frame: u64,
    /// The normalized correlation there: 1 for the marker alone.
    pub score: f64,
}

/// The sum of the products of two equal lengths of samples.
///
/// Eight sums run side by side, so that the compiler can do the work eight
/// samples at a time: This is done once for every sample that arrives.
fn dot(a: &[f32], b: &[f32]) -> f64 {
    const LANES: usize = 8;
    let mut sums = [0f32; LANES];
    let ((whole_a, rest_a), (whole_b, rest_b)) = (a.as_chunks::<LANES>(), b.as_chunks::<LANES>());
    let rest: f32 = rest_a.iter().zip(rest_b).map(|(x, y)| x * y).sum();
    for (xs, ys) in whole_a.iter().zip(whole_b) {
        for ((sum, x), y) in sums.iter_mut().zip(xs).zip(ys) {
            *sum += x * y;
        }
    }
    f64::from(sums.iter().sum::<f32>() + rest)
}

/// The detector: Samples go in as they arrive, and the offsets of the
/// markers among them come out. It keeps the last marker's length of samples
/// and nothing else.
pub(crate) struct Detector {
    reference: Vec<f32>,
    /// The last `FRAMES` samples, written twice, a marker's length apart, so
    /// that the window is always one unbroken slice.
    window: Vec<f32>,
    /// Where the next sample is written, below `FRAMES`.
    at: usize,
    /// Samples fed so far.
    seen: u64,
    /// How many samples of the window are not zero. A window of silence is
    /// skipped, and silence is most of what a monitor carries.
    sounding: usize,
    /// The best window since the threshold was first reached, and the frame
    /// the search for a better one ends at.
    candidate: Option<(Detection, u64)>,
    /// No window that starts before this frame is looked at: It would
    /// overlap a marker already found.
    quiet_until: u64,
    found: Vec<Detection>,
}

impl Detector {
    /// A detector for a stream of mono samples at `rate`, or why none is
    /// made.
    pub(crate) fn for_rate(rate: u32) -> Result<Self, String> {
        if rate != RATE {
            return Err(format!(
                "the stream's rate is {rate} Hz and the marker is defined at {RATE} Hz. Nothing \
                 is resampled here, so no marker is looked for"
            ));
        }
        Ok(Self {
            reference: reference(),
            window: vec![0.0; 2 * FRAMES],
            at: 0,
            seen: 0,
            sounding: 0,
            candidate: None,
            quiet_until: 0,
            found: Vec::new(),
        })
    }

    /// The score of the window that ends with the newest sample.
    fn score(&self) -> f64 {
        let window = &self.window[self.at..self.at + FRAMES];
        let energy: f64 = window.iter().map(|sample| f64::from(*sample).powi(2)).sum();
        if energy <= 0.0 {
            return 0.0;
        }
        dot(window, &self.reference) / (energy * FRAMES as f64).sqrt()
    }

    fn feed_one(&mut self, sample: f32) {
        let old = self.window[self.at];
        self.window[self.at] = sample;
        self.window[self.at + FRAMES] = sample;
        self.at = (self.at + 1) % FRAMES;
        self.seen += 1;
        self.sounding = self.sounding + usize::from(sample != 0.0) - usize::from(old != 0.0);

        let Some(first_frame) = self.seen.checked_sub(FRAMES as u64) else {
            return;
        };
        if let Some((best, search_ends)) = self.candidate
            && first_frame >= search_ends
        {
            self.found.push(best);
            self.quiet_until = best.first_frame + FRAMES as u64;
            self.candidate = None;
        }
        if first_frame < self.quiet_until || self.sounding == 0 {
            return;
        }
        let score = self.score();
        // A sample that is not a number makes a score that is not one.
        if score.is_nan() || score < THRESHOLD {
            return;
        }
        let here = Detection { first_frame, score };
        self.candidate = match self.candidate {
            None => Some((here, first_frame + FRAMES as u64)),
            Some((best, search_ends)) if score > best.score => Some((here, search_ends)),
            kept => kept,
        };
    }

    pub(crate) fn feed(&mut self, samples: &[f32]) {
        for sample in samples {
            self.feed_one(*sample);
        }
    }

    /// The markers found. A window that reached the threshold just before
    /// the stream ended is taken as it stands: No later sample can better it.
    pub(crate) fn finish(mut self) -> Vec<Detection> {
        if let Some((best, _)) = self.candidate.take() {
            self.found.push(best);
        }
        self.found
    }
}

/// Mono samples from interleaved F32 little-endian frames: The mean of each
/// frame's channels. Bytes short of a whole frame at the end are left out.
pub(crate) fn mono_of(bytes: &[u8], channels: usize) -> Vec<f32> {
    let channels = channels.max(1);
    bytes
        .chunks_exact(BYTES_PER_SAMPLE * channels)
        .map(|frame| {
            let sum: f32 = frame
                .as_chunks::<BYTES_PER_SAMPLE>()
                .0
                .iter()
                .map(|sample| f32::from_le_bytes(*sample))
                .sum();
            sum / channels as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uniform noise in -1..1 from a fixed seed, so a test is the same run
    /// every time.
    fn noise(len: usize, mut seed: u64) -> Vec<f32> {
        (0..len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                ((seed >> 40) as f32 / (1u64 << 23) as f32) - 1.0
            })
            .collect()
    }

    /// A stream of `len` samples of `floor` with the marker added at each of
    /// `offsets`, at a level.
    fn stream(floor: &[f32], offsets: &[usize], level_dbfs: f64) -> Vec<f32> {
        let mut out = floor.to_vec();
        let marker = samples(level_dbfs);
        for offset in offsets {
            for (slot, sample) in out[*offset..].iter_mut().zip(&marker) {
                *slot += sample;
            }
        }
        out
    }

    fn found_in(samples: &[f32], block: usize) -> Vec<Detection> {
        let mut detector = Detector::for_rate(RATE).unwrap();
        for part in samples.chunks(block) {
            detector.feed(part);
        }
        detector.finish()
    }

    #[test]
    fn the_register_runs_through_every_state_before_it_repeats() {
        let sequence = chips();
        assert_eq!(sequence.len(), 2047);
        // A maximum length sequence has one more one than zeros.
        assert_eq!(sequence.iter().filter(|chip| **chip > 0.0).count(), 1024);
        // And its correlation with itself, taken around the circle, is -1 at
        // every shift but zero, which only a sequence of full period has.
        for shift in [1usize, 2, 3, 100, 1023, 2046] {
            let sum: f32 = (0..CHIPS)
                .map(|i| sequence[i] * sequence[(i + shift) % CHIPS])
                .sum();
            assert!((sum + 1.0).abs() < f32::EPSILON, "shift {shift}: {sum}");
        }
    }

    #[test]
    fn the_marker_is_4094_samples_of_plus_and_minus_the_level() {
        let full = reference();
        assert_eq!(full.len(), FRAMES);
        assert_eq!(FRAMES, 4094);
        let (plus, minus) = (1f32.to_bits(), (-1f32).to_bits());
        assert!(
            full.iter()
                .all(|s| s.to_bits() == plus || s.to_bits() == minus)
        );
        assert!(
            full.as_chunks::<2>()
                .0
                .iter()
                .all(|pair| pair[0].to_bits() == pair[1].to_bits())
        );

        let quiet = samples(DEFAULT_LEVEL_DBFS);
        assert!(quiet.iter().all(|s| (s.abs() - 0.01).abs() < 1e-7));
        assert!((amplitude_of(-20.0) - 0.1).abs() < 1e-12);
        assert!((amplitude_of(0.0) - 1.0).abs() < 1e-12);
        // Two runs make the same samples: Nothing in it is random.
        assert_eq!(samples(-40.0), samples(-40.0));
        assert_eq!(NAME, "mls-11x2");
    }

    #[test]
    fn a_level_outside_the_range_is_refused_with_the_range() {
        assert!(level_refused(-40.0).is_none());
        assert!(level_refused(0.0).is_none());
        assert!(level_refused(-90.0).is_none());
        assert!(level_refused(3.0).unwrap().contains("-90 to 0 dBFS"));
        assert!(level_refused(-120.0).is_some());
        assert!(level_refused(f64::NAN).is_some());
    }

    #[test]
    fn a_marker_in_silence_is_found_at_its_exact_offset_at_any_level() {
        for (offset, level) in [(0usize, -40.0), (1, -40.0), (777, -6.0), (5000, -80.0)] {
            let heard = stream(&vec![0.0; offset + FRAMES + 600], &[offset], level);
            let found = found_in(&heard, 1024);
            assert_eq!(found.len(), 1, "offset {offset}");
            assert_eq!(found[0].first_frame, offset as u64);
            assert!((found[0].score - 1.0).abs() < 1e-4, "{}", found[0].score);
        }
    }

    #[test]
    fn the_offset_does_not_depend_on_how_the_samples_were_cut_into_buffers() {
        let heard = stream(&vec![0.0; 3 * FRAMES], &[2999], -40.0);
        for block in [1usize, 7, 256, 1024, 4094, 3 * FRAMES] {
            let found = found_in(&heard, block);
            assert_eq!(found.len(), 1, "block {block}");
            assert_eq!(found[0].first_frame, 2999, "block {block}");
        }
    }

    #[test]
    fn a_marker_under_louder_noise_is_found_at_its_exact_offset() {
        // The marker at a tenth of full scale under noise whose power is
        // three times the marker's: About 5 dB below it.
        let floor: Vec<f32> = noise(2 * FRAMES + 900, 0x9e37_79b9_7f4a_7c15)
            .into_iter()
            .map(|sample| sample * 0.3)
            .collect();
        let heard = stream(&floor, &[1234], -20.0);
        let found = found_in(&heard, 512);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].first_frame, 1234);
        assert!(found[0].score > THRESHOLD && found[0].score < 0.75);
    }

    #[test]
    fn noise_alone_and_silence_alone_hold_no_marker() {
        let loud = noise(3 * FRAMES, 0x0123_4567_89ab_cdef);
        assert_eq!(found_in(&loud, 1024).len(), 0);
        assert_eq!(found_in(&vec![0.0; 3 * FRAMES], 1024).len(), 0);
        // A marker cut off before its end is not one.
        let cut = stream(&vec![0.0; FRAMES + 100], &[100], -40.0);
        assert_eq!(found_in(&cut[..FRAMES], 1024).len(), 0);
    }

    #[test]
    fn no_window_beside_a_marker_in_silence_reaches_the_threshold_but_its_neighbors() {
        // Every window that overlaps the marker, scored: The one at the
        // offset is 1, the two beside it are near a half, and nothing else
        // comes near the threshold, which is what makes the offset exact.
        let offset = FRAMES;
        let heard = stream(&vec![0.0; 3 * FRAMES], &[offset], -30.0);
        let full = reference();
        let mut worst = 0f64;
        for start in 1..2 * FRAMES {
            if start.abs_diff(offset) <= 1 {
                continue;
            }
            let window = &heard[start..start + FRAMES];
            let energy: f64 = window.iter().map(|s| f64::from(*s).powi(2)).sum();
            if energy > 0.0 {
                worst = worst.max(dot(window, &full).abs() / (energy * FRAMES as f64).sqrt());
            }
        }
        assert!(worst < THRESHOLD / 2.0, "{worst}");
    }

    #[test]
    fn each_of_several_markers_is_found_once() {
        let offsets = [300usize, 300 + 2 * FRAMES, 300 + 4 * FRAMES + 17];
        let heard = stream(&vec![0.0; 300 + 6 * FRAMES], &offsets, -40.0);
        let found: Vec<u64> = found_in(&heard, 1000)
            .iter()
            .map(|detection| detection.first_frame)
            .collect();
        assert_eq!(found, offsets.map(|offset| offset as u64));
    }

    #[test]
    fn a_stream_of_another_rate_is_refused_and_nothing_is_resampled() {
        for rate in [44_100, 96_000, 0] {
            let Err(why) = Detector::for_rate(rate) else {
                panic!("{rate} Hz was taken");
            };
            assert!(why.contains(&format!("{rate} Hz")), "{why}");
            assert!(why.contains("48000 Hz"), "{why}");
            assert!(why.contains("Nothing is resampled"), "{why}");
        }
        assert!(Detector::for_rate(48_000).is_ok());
    }

    #[test]
    fn a_marker_played_at_another_rate_is_not_taken_for_one() {
        // What 44.1 kHz playback of the marker is in a 48 kHz stream: Each
        // sample stretched, here by taking the nearest. It is no longer the
        // marker, and it is not found as one.
        let marker = samples(-20.0);
        let stretched: Vec<f32> = (0..FRAMES * 48_000 / 44_100)
            .map(|i| marker[i * 44_100 / 48_000])
            .collect();
        let mut heard = vec![0.0; 500];
        heard.extend(stretched);
        heard.extend(vec![0.0; FRAMES]);
        assert_eq!(found_in(&heard, 1024).len(), 0);
    }

    #[test]
    fn frames_of_several_channels_are_read_as_their_mean() {
        let mut bytes = Vec::new();
        for sample in [0.5f32, -0.25, 1.0, 1.0] {
            bytes.extend(sample.to_le_bytes());
        }
        assert_eq!(mono_of(&bytes, 1), [0.5, -0.25, 1.0, 1.0]);
        assert_eq!(mono_of(&bytes, 2), [0.125, 1.0]);
        // A frame that is not whole is left out.
        assert_eq!(mono_of(&bytes[..14], 2), [0.125]);
        assert_eq!(mono_of(&[], 2).len(), 0);
    }

    fn schedule() -> Schedule {
        Schedule {
            lead_frames: 2400,
            interval_frames: 24_000,
            repeat: 2,
            tail_frames: 1000,
        }
    }

    fn buffer(playhead: &mut Playhead, frames: usize) -> (Vec<f32>, Option<MarkerPart>) {
        let mut bytes = vec![0xffu8; frames * BYTES_PER_SAMPLE];
        let part = playhead.fill(&mut bytes);
        (mono_of(&bytes, 1), part)
    }

    #[test]
    fn a_marker_begins_with_the_first_buffer_at_or_after_its_due_frame() {
        let mut playhead = Playhead::new(schedule(), -40.0);
        let marker = samples(-40.0);
        // Two buffers of silence: 2048 frames, short of the lead of 2400.
        for _ in 0..2 {
            let (heard, part) = buffer(&mut playhead, 1024);
            assert!(part.is_none());
            assert!(heard.iter().all(|sample| *sample == 0.0));
        }
        // The third starts at 2048, which is before the marker is due, so it
        // is silence too, and the marker begins with the fourth, at 3072.
        assert!(buffer(&mut playhead, 1024).1.is_none());
        let mut played = Vec::new();
        let mut parts = Vec::new();
        for _ in 0..4 {
            let (heard, part) = buffer(&mut playhead, 1024);
            played.extend(heard);
            parts.push(part.unwrap());
        }
        assert_eq!(
            parts[0],
            MarkerPart {
                index: 0,
                first_frame: 3072,
                marker_frame: 0,
                offset_in_buffer: 0,
                frames: 1024,
            }
        );
        assert_eq!(parts[3].marker_frame, 3072);
        // The last part is the 1022 frames left, and silence follows it in
        // the same buffer.
        assert_eq!(parts[3].frames, 1022);
        assert_eq!(played[..FRAMES], marker[..]);
        assert!(played[FRAMES..].iter().all(|sample| *sample == 0.0));
        assert!(!playhead.done());
    }

    #[test]
    fn a_run_plays_every_marker_and_ends_after_the_tail() {
        let mut playhead = Playhead::new(schedule(), -40.0);
        let mut heard = Vec::new();
        let mut begun = Vec::new();
        let mut buffers = 0;
        while !playhead.done() {
            let (samples, part) = buffer(&mut playhead, 480);
            if let Some(part) = part.filter(|part| part.marker_frame == 0) {
                assert_eq!(part.first_frame, heard.len() as u64);
                begun.push((part.index, part.first_frame));
            }
            heard.extend(samples);
            buffers += 1;
            assert!(buffers < 1000, "the run does not end");
        }
        // Due at 2400 and at 26400; 480-frame buffers start on both.
        assert_eq!(begun, [(0, 2400), (1, 26_400)]);
        assert_eq!(playhead.written(), heard.len() as u64);
        // The run is over within a buffer of the schedule's own length.
        assert!(heard.len() as u64 >= schedule().frames());
        assert!(heard.len() as u64 - schedule().frames() < 480);

        // What was played is what the detector finds, at the same frames.
        let found: Vec<u64> = found_in(&heard, 480)
            .iter()
            .map(|detection| detection.first_frame)
            .collect();
        assert_eq!(found, [2400, 26_400]);
    }

    #[test]
    fn a_buffer_larger_than_the_marker_holds_it_whole_from_its_first_frame() {
        let mut playhead = Playhead::new(
            Schedule {
                lead_frames: 0,
                interval_frames: Schedule::SHORTEST_INTERVAL_FRAMES,
                repeat: 1,
                tail_frames: 0,
            },
            -40.0,
        );
        let (heard, part) = buffer(&mut playhead, 8192);
        assert_eq!(
            part,
            Some(MarkerPart {
                index: 0,
                first_frame: 0,
                marker_frame: 0,
                offset_in_buffer: 0,
                frames: FRAMES as u64,
            })
        );
        assert_eq!(heard[..FRAMES], samples(-40.0)[..]);
        assert!(heard[FRAMES..].iter().all(|sample| *sample == 0.0));
        assert!(playhead.done());
    }
}
