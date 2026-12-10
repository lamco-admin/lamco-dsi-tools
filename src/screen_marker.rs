//! The screen marker: A frame counter drawn as a block of large solid cells,
//! and the reader that finds it in a captured buffer.
//!
//! A capture route hands a client pixels and no word on which frame of a
//! window they show. The marker is that word. A window of the toolkit draws
//! it, with a counter that goes up by one for each frame it commits, and a
//! capture taken with pixel reading on looks for it in each buffer and records
//! the counter it reads. Two captures then pair by counter, which is what the
//! time from a commit to the captured buffer is measured through.
//!
//! # Encoding
//!
//! The marker is a square of 9 by 9 cells. A cell is one solid color, dark
//! (black) or light (white), so that a cell is told from its luma alone:
//! Color conversion, a limited range and chroma subsampling leave black and
//! white apart, and scaling moves an edge by a fraction of a cell and leaves
//! a cell's middle as it was.
//!
//! ```text
//!   . . . . . . . . .      .  light, the quiet zone
//!   . # . # # # . # .      #  dark
//!   . # d d d d d # .      d  one data bit: Light is 1, dark is 0
//!   . # d d d d d # .
//!   . # d d d d d # .
//!   . # d d d d d # .
//!   . # d d d d d # .
//!   . # . # # # . # .
//!   . . . . . . . . .
//! ```
//!
//! The outer ring is the quiet zone, light, one cell wide. Inside it is a
//! block of 7 by 7 cells. Its first and last rows are the finder: Dark,
//! light, three dark, light, dark, which along a row of pixels is five runs
//! of the lengths 1, 1, 3, 1, 1 whatever the scale. Its first and last
//! columns are dark rails, which give the block's height. The 5 by 5 cells
//! between them carry 25 bits, row by row from the top left, the most
//! significant first:
//!
//! - 1 bit, the emitter: 0 for the animation of `dsido screen animate`, 1
//!   for the window of `dsisee input witness --markers`.
//! - 16 bits, the counter: The frame's number modulo 65536.
//! - 8 bits, the check value: A CRC-8 (polynomial 0x07, started at 0xFF) over
//!   the three bytes emitter, counter high, counter low.
//!
//! # Cell size
//!
//! A cell is 24 pixels of the window's buffer, so the marker is 216 pixels
//! square. A window smaller than that gets smaller cells, down to 6 pixels,
//! and a window too small for those gets no marker. The reader finds cells of
//! 5 buffer pixels and more, which is a marker scaled down to a fifth.
//!
//! # Error detection
//!
//! A reading is taken for a counter only when the finder rows and the rails
//! are where the run of pixels said they would be and the check value agrees
//! with the other 17 bits. A block that is found and whose check value does
//! not agree is tried once more with its rows in reverse order, since a
//! capture route may hand a buffer over upside down, and is otherwise
//! reported as found and not decodable. Each reading carries a confidence:
//! The smallest distance of any cell's mean luma from the middle of the
//! range, as a fraction of that half range, so 1 is cells of pure black and
//! white and a value near 0 is a cell that could have been read either way.
//! It is kept in thousandths.
//!
//! Nothing here touches the system or keeps a pixel: The painter makes rows
//! for a buffer its caller owns, and the reader is given bytes and gives back
//! a counter, a place and a confidence.

/// The cells along one side of the marker, the quiet zone included.
#[cfg(any(test, feature = "input"))]
pub(crate) const MARKER_CELLS: u32 = 9;

/// The cells along one side of the block inside the quiet zone.
const BLOCK_CELLS: usize = 7;

/// The data cells along one side.
const DATA_CELLS: usize = 5;

/// A cell's size in the pixels of the window's buffer, in a window that has
/// the room.
#[cfg(any(test, feature = "input"))]
pub(crate) const CELL_PX: u32 = 24;

/// The smallest cell a window draws. Below it a compositor that scales the
/// output down by half leaves less than the reader finds.
#[cfg(any(test, feature = "input"))]
const SMALLEST_CELL_PX: u32 = 6;

/// One finder row of the block: Dark, light, three dark, light, dark.
const FINDER: [bool; BLOCK_CELLS] = [false, true, false, false, false, true, false];

/// Which of the toolkit's windows drew a marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Emitter {
    /// `dsido screen animate`, which presents on its own initiative.
    Animation,
    /// `dsisee input witness --markers`, which presents in answer to input.
    Witness,
}

impl Emitter {
    /// The name a record gives the emitter.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Animation => "animation",
            Self::Witness => "witness",
        }
    }

    fn bit(self) -> u8 {
        match self {
            Self::Animation => 0,
            Self::Witness => 1,
        }
    }
}

/// CRC-8 with the polynomial 0x07, started at 0xFF. Starting above zero keeps
/// a block of one solid color from carrying a valid check value.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0xFF, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            if crc & 0x80 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x07
            }
        })
    })
}

/// The 25 data bits of a marker, the most significant first.
fn payload(counter: u16, emitter: Emitter) -> u32 {
    let [high, low] = counter.to_be_bytes();
    let check = crc8(&[emitter.bit(), high, low]);
    (u32::from(emitter.bit()) << 24) | (u32::from(counter) << 8) | u32::from(check)
}

/// What 25 data bits say, when their check value agrees.
#[cfg(any(test, feature = "capture"))]
fn decoded(bits: u32) -> Option<(u16, Emitter)> {
    let emitter = if bits >> 24 & 1 == 0 {
        Emitter::Animation
    } else {
        Emitter::Witness
    };
    let counter = (bits >> 8 & 0xFFFF) as u16;
    (payload(counter, emitter) == bits).then_some((counter, emitter))
}

/// The cells of a marker, row by row, the quiet zone included. Light is true.
#[cfg(any(test, feature = "input"))]
pub(crate) fn cells(counter: u16, emitter: Emitter) -> [[bool; 9]; 9] {
    let bits = payload(counter, emitter);
    let mut grid = [[true; 9]; 9];
    for (row, line) in grid.iter_mut().enumerate().skip(1).take(BLOCK_CELLS) {
        for (column, cell) in line.iter_mut().enumerate().skip(1).take(BLOCK_CELLS) {
            let (block_row, block_column) = (row - 1, column - 1);
            *cell = if block_row == 0 || block_row == BLOCK_CELLS - 1 {
                FINDER[block_column]
            } else if block_column == 0 || block_column == BLOCK_CELLS - 1 {
                false
            } else {
                let index = (block_row - 1) * DATA_CELLS + (block_column - 1);
                bits >> (24 - index) & 1 == 1
            };
        }
    }
    grid
}

/// The cell size a window of this size draws its marker with. Nothing for a
/// window too small to carry one.
#[cfg(any(test, feature = "input"))]
pub(crate) fn cell_px_for((width, height): (u32, u32)) -> Option<u32> {
    let fits = width.min(height) / MARKER_CELLS;
    (fits >= SMALLEST_CELL_PX).then_some(fits.min(CELL_PX))
}

/// One row of pixels through a row of cells, as the bytes of an XRGB8888
/// buffer: Every pixel of a cell is black or white, and the byte no channel
/// uses is zero.
#[cfg(any(test, feature = "input"))]
pub(crate) fn pixel_row(cells: &[bool; 9], cell_px: u32) -> Vec<u8> {
    cells
        .iter()
        .flat_map(|light| {
            let pixel: [u8; 4] = if *light {
                [0xFF, 0xFF, 0xFF, 0]
            } else {
                [0, 0, 0, 0]
            };
            std::iter::repeat_n(pixel, cell_px as usize).flatten()
        })
        .collect()
}

/// Where in a pixel of four bytes each color is.
#[cfg(any(test, feature = "capture"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PixelLayout {
    red: usize,
    green: usize,
    blue: usize,
}

#[cfg(any(test, feature = "capture"))]
impl PixelLayout {
    /// Blue first: `wl_shm`'s `Xrgb8888` and `Argb8888`, which are words of
    /// 32 bits in little-endian order, and SPA's `BGRx` and `BGRA`.
    pub(crate) const BLUE_FIRST: Self = Self {
        red: 2,
        green: 1,
        blue: 0,
    };

    /// Red first: `wl_shm`'s `Xbgr8888` and `Abgr8888`, and SPA's `RGBx` and
    /// `RGBA`.
    pub(crate) const RED_FIRST: Self = Self {
        red: 0,
        green: 1,
        blue: 2,
    };

    /// The layout of a format, by the name `wl_shm` or SPA gives it. Nothing
    /// for a format the reader does not know: A buffer in one is recorded as
    /// not read, and is never read as if it were another.
    pub(crate) fn named(format: &str) -> Option<Self> {
        match format {
            "Xrgb8888" | "Argb8888" | "BGRx" | "BGRA" => Some(Self::BLUE_FIRST),
            "Xbgr8888" | "Abgr8888" | "RGBx" | "RGBA" => Some(Self::RED_FIRST),
            _ => None,
        }
    }

    /// Where in a pixel the three colors are, red, green and blue. The
    /// fourth byte is the one none of them names.
    #[cfg(feature = "capture")]
    pub(crate) fn color_bytes(self) -> [usize; 3] {
        [self.red, self.green, self.blue]
    }
}

/// A buffer of pixels, four bytes each, as a capture route delivered it.
#[cfg(any(test, feature = "capture"))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame<'a> {
    pub bytes: &'a [u8],
    pub width: u32,
    pub height: u32,
    /// Bytes from the start of one row to the start of the next.
    pub stride: u32,
    pub layout: PixelLayout,
}

/// Where a marker's block of 7 by 7 cells was found, in buffer pixels.
#[cfg(any(test, feature = "capture"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// What looking for a marker in one buffer gave.
#[cfg(any(test, feature = "capture"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reading {
    Decoded {
        counter: u16,
        emitter: Emitter,
        place: Place,
        /// In thousandths: 1000 is cells of pure black and white.
        confidence: u16,
        /// The rows were read from the bottom up.
        flipped: bool,
    },
    /// The finder rows and the rails are there, and the cells between them
    /// carry no valid check value.
    NotDecodable {
        place: Place,
        confidence: u16,
    },
    NotFound,
}

/// Luma below this is dark, and at or above it light.
#[cfg(any(test, feature = "capture"))]
const MIDDLE: u32 = 128;

/// Every this many rows of a buffer are searched for the finder. A finder row
/// is as high as a cell, so cells of five pixels and more are crossed.
#[cfg(any(test, feature = "capture"))]
const ROW_STEP: usize = 4;

/// The fewest pixels a cell may be wide for a run of pixels to count.
#[cfg(any(test, feature = "capture"))]
const SMALLEST_UNIT: f64 = 3.0;

/// How many runs that look like a finder are followed up in one buffer. A
/// screen of stripes has many, and the search has to end.
#[cfg(any(test, feature = "capture"))]
const MOST_CANDIDATES: usize = 64;

#[cfg(any(test, feature = "capture"))]
impl Frame<'_> {
    /// Whether the bytes hold every pixel the geometry names.
    pub(crate) fn is_whole(&self) -> bool {
        let (width, height, stride) = (
            self.width as usize,
            self.height as usize,
            self.stride as usize,
        );
        width > 0
            && height > 0
            && stride >= width * 4
            && stride * (height - 1) + width * 4 <= self.bytes.len()
    }

    /// The luma of one pixel, 0 to 255, by the weights of BT.601. Nothing
    /// outside the buffer.
    fn luma(&self, x: usize, y: usize) -> Option<u32> {
        if x >= self.width as usize || y >= self.height as usize {
            return None;
        }
        let at = y * self.stride as usize + x * 4;
        let pixel = self.bytes.get(at..at + 4)?;
        let channel = |index: usize| u32::from(pixel[index]);
        Some(
            (77 * channel(self.layout.red)
                + 150 * channel(self.layout.green)
                + 29 * channel(self.layout.blue))
                >> 8,
        )
    }

    fn is_dark(&self, x: usize, y: usize) -> bool {
        self.luma(x, y).is_some_and(|luma| luma < MIDDLE)
    }

    /// The mean luma of nine points around the middle of a cell of a block.
    fn cell_luma(&self, place: Place, column: usize, row: usize) -> Option<f64> {
        let cell_width = f64::from(place.width) / BLOCK_CELLS as f64;
        let cell_height = f64::from(place.height) / BLOCK_CELLS as f64;
        let mut sum = 0;
        for across in [-0.2, 0.0, 0.2] {
            for down in [-0.2, 0.0, 0.2] {
                let x = f64::from(place.x) + (column as f64 + 0.5 + across) * cell_width;
                let y = f64::from(place.y) + (row as f64 + 0.5 + down) * cell_height;
                sum += self.luma(x as usize, y as usize)?;
            }
        }
        Some(f64::from(sum) / 9.0)
    }

    /// Read a block at a place: Nothing when its finder rows and rails are
    /// not there, which is no marker at this place.
    fn read_block(&self, place: Place) -> Option<Reading> {
        let mut light = [[false; BLOCK_CELLS]; BLOCK_CELLS];
        let mut confidence: f64 = 1.0;
        for (row, line) in light.iter_mut().enumerate() {
            for (column, cell) in line.iter_mut().enumerate() {
                let luma = self.cell_luma(place, column, row)?;
                *cell = luma >= f64::from(MIDDLE);
                // From the middle of the range, 127.5, so that pure black
                // and pure white are both 1.
                confidence = confidence.min((luma - 127.5).abs() / 127.5);
            }
        }
        let framed = light[0] == FINDER
            && light[BLOCK_CELLS - 1] == FINDER
            && light.iter().all(|line| !line[0] && !line[BLOCK_CELLS - 1]);
        if !framed {
            return None;
        }
        let confidence = (confidence.clamp(0.0, 1.0) * 1000.0).round() as u16;
        let bits = |from_the_bottom: bool| {
            (0..DATA_CELLS * DATA_CELLS).fold(0u32, |bits, index| {
                let row = index / DATA_CELLS;
                let row = if from_the_bottom {
                    DATA_CELLS - 1 - row
                } else {
                    row
                };
                bits << 1 | u32::from(light[row + 1][index % DATA_CELLS + 1])
            })
        };
        for flipped in [false, true] {
            if let Some((counter, emitter)) = decoded(bits(flipped)) {
                return Some(Reading::Decoded {
                    counter,
                    emitter,
                    place,
                    confidence,
                    flipped,
                });
            }
        }
        Some(Reading::NotDecodable { place, confidence })
    }

    /// The block a finder-like run of pixels belongs to: The rail under the
    /// run's first cell is followed up and down, which gives the height.
    fn block_around(&self, start: usize, unit: f64, y: usize) -> Option<Place> {
        let rail = start + (unit / 2.0) as usize;
        let reach = (unit * 12.0) as usize;
        let top = (0..=y)
            .rev()
            .take(reach)
            .take_while(|row| self.is_dark(rail, *row))
            .last()?;
        let bottom = (y..self.height as usize)
            .take(reach)
            .take_while(|row| self.is_dark(rail, *row))
            .last()?;
        let height = bottom - top + 1;
        let cell_height = height as f64 / BLOCK_CELLS as f64;
        // A marker is scaled alike in both directions, or nearly.
        if cell_height < unit * 0.6 || cell_height > unit * 1.6 {
            return None;
        }
        Some(Place {
            x: start as u32,
            y: top as u32,
            width: (unit * BLOCK_CELLS as f64).round() as u32,
            height: height as u32,
        })
    }

    /// Follow up each finder-like run of one row of pixels. The runs of the
    /// row are dark and light by turns; a finder is five of them, dark first,
    /// of the lengths 1, 1, 3, 1, 1, with at least half a cell of light on
    /// either side.
    fn search_row(&self, y: usize, tried: &mut usize) -> Option<Reading> {
        // (starts dark, first pixel, length), for the last seven runs.
        let mut runs: [(bool, usize, usize); 7] = [(false, 0, 0); 7];
        let mut closed = 0usize;
        let mut current: Option<(bool, usize)> = None;
        let width = self.width as usize;
        for x in 0..=width {
            let dark = (x < width).then(|| self.is_dark(x, y));
            let Some((was_dark, began)) = current else {
                current = dark.map(|dark| (dark, x));
                continue;
            };
            if dark == Some(was_dark) {
                continue;
            }
            runs.rotate_left(1);
            runs[6] = (was_dark, began, x - began);
            closed += 1;
            current = dark.map(|dark| (dark, x));
            // The last run closed is the light after the finder.
            if closed < 7 || was_dark {
                continue;
            }
            let lengths = runs.map(|(_, _, length)| length as f64);
            let unit = lengths[1..6].iter().sum::<f64>() / BLOCK_CELLS as f64;
            let one = |length: f64| length >= unit * 0.5 && length <= unit * 1.5;
            let finder = unit >= SMALLEST_UNIT
                && one(lengths[1])
                && one(lengths[2])
                && lengths[3] >= unit * 2.5
                && lengths[3] <= unit * 3.5
                && one(lengths[4])
                && one(lengths[5])
                && lengths[0] >= unit * 0.5
                && lengths[6] >= unit * 0.5;
            if !finder {
                continue;
            }
            *tried += 1;
            let found = self
                .block_around(runs[1].1, unit, y)
                .and_then(|place| self.read_block(place));
            if found.is_some() || *tried >= MOST_CANDIDATES {
                return found;
            }
        }
        None
    }
}

/// Read the marker at a place, when one is there: What a caller that has
/// only that part of a buffer at hand asks. Nothing means the place holds no
/// marker's frame, and says nothing of the rest of the buffer.
#[cfg(any(test, feature = "capture"))]
pub(crate) fn read_at(frame: &Frame<'_>, place: Place) -> Option<Reading> {
    if !frame.is_whole() {
        return None;
    }
    frame.read_block(place)
}

/// Look for a marker in a buffer. `last` is where the buffer before this one
/// had it, which is looked at first: A window that has not moved is read
/// without a search.
#[cfg(any(test, feature = "capture"))]
pub(crate) fn read(frame: &Frame<'_>, last: Option<Place>) -> Reading {
    if !frame.is_whole() {
        return Reading::NotFound;
    }
    if let Some(found) = last.and_then(|place| frame.read_block(place)) {
        return found;
    }
    let mut tried = 0;
    (0..frame.height as usize)
        .step_by(ROW_STEP)
        .find_map(|y| {
            if tried >= MOST_CANDIDATES {
                return Some(Reading::NotFound);
            }
            frame.search_row(y, &mut tried)
        })
        .unwrap_or(Reading::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen with a marker on it, as a capture route might deliver it.
    struct Screen {
        width: u32,
        height: u32,
        stride: u32,
        layout: PixelLayout,
        bytes: Vec<u8>,
    }

    /// A small generator of the same numbers on every run.
    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as u32
        }
    }

    impl Screen {
        /// A screen of one gray, with rows longer than their pixels.
        fn gray(width: u32, height: u32, layout: PixelLayout, alpha: u8) -> Self {
            let stride = width * 4 + 12;
            let mut bytes = vec![0x5A; (stride * height) as usize];
            for pixel in bytes.as_chunks_mut::<4>().0 {
                pixel[3] = alpha;
            }
            Self {
                width,
                height,
                stride,
                layout,
                bytes,
            }
        }

        fn put(&mut self, x: u32, y: u32, luma: u8) {
            if x >= self.width || y >= self.height {
                return;
            }
            let at = (y * self.stride + x * 4) as usize;
            self.bytes[at + self.layout.red] = luma;
            self.bytes[at + self.layout.green] = luma;
            self.bytes[at + self.layout.blue] = luma;
        }

        /// Draw a marker with its quiet zone at `origin`, each cell `cell`
        /// pixels wide and high, which need not be whole numbers.
        fn draw(&mut self, grid: &[[bool; 9]; 9], origin: (u32, u32), cell: (f64, f64)) {
            let across = (cell.0 * 9.0).round() as u32;
            let down = (cell.1 * 9.0).round() as u32;
            for y in 0..down {
                for x in 0..across {
                    let column = ((f64::from(x) + 0.5) / cell.0) as usize;
                    let row = ((f64::from(y) + 0.5) / cell.1) as usize;
                    let light = grid[row.min(8)][column.min(8)];
                    self.put(origin.0 + x, origin.1 + y, if light { 255 } else { 0 });
                }
            }
        }

        /// What a scaler's filter does to edges: Each pixel becomes the mean
        /// of itself and its four neighbors.
        fn blur(&mut self) {
            let before = self.bytes.clone();
            let stride = self.stride as usize;
            for y in 1..self.height as usize - 1 {
                for x in 1..self.width as usize - 1 {
                    for channel in 0..3 {
                        let at = y * stride + x * 4 + channel;
                        let sum = u32::from(before[at])
                            + u32::from(before[at - 4])
                            + u32::from(before[at + 4])
                            + u32::from(before[at - stride])
                            + u32::from(before[at + stride]);
                        self.bytes[at] = (sum / 5) as u8;
                    }
                }
            }
        }

        /// Add up to `most` to or take it from every color byte, and put
        /// anything at all in the fourth byte.
        fn disturb(&mut self, most: u32, seed: u64) {
            let mut noise = Noise(seed);
            for pixel in self.bytes.as_chunks_mut::<4>().0 {
                for channel in [self.layout.red, self.layout.green, self.layout.blue] {
                    let shift = (noise.next() % (2 * most + 1)).cast_signed() - most.cast_signed();
                    pixel[channel] = (i32::from(pixel[channel]) + shift).clamp(0, 255) as u8;
                }
                pixel[3] = noise.next() as u8;
            }
        }

        /// The limited range a video path maps full range onto: 16 to 235.
        fn limit_range(&mut self) {
            for pixel in self.bytes.as_chunks_mut::<4>().0 {
                for channel in [self.layout.red, self.layout.green, self.layout.blue] {
                    pixel[channel] = (16 + u32::from(pixel[channel]) * 219 / 255) as u8;
                }
            }
        }

        fn frame(&self) -> Frame<'_> {
            Frame {
                bytes: &self.bytes,
                width: self.width,
                height: self.height,
                stride: self.stride,
                layout: self.layout,
            }
        }
    }

    fn counter_of(reading: Reading) -> (u16, Emitter, bool) {
        match reading {
            Reading::Decoded {
                counter,
                emitter,
                flipped,
                ..
            } => (counter, emitter, flipped),
            other => panic!("not decoded: {other:?}"),
        }
    }

    #[test]
    fn the_check_value_is_the_crc_8_of_the_standard() {
        // CRC-8 with the polynomial 0x07 gives 0xF4 for "123456789" when it
        // is started at zero; started at 0xFF it gives 0xFB.
        assert_eq!(crc8(b"123456789"), 0xFB);
        // A block of one color carries no valid check value.
        assert!(decoded(0).is_none());
        assert!(decoded(0x01FF_FFFF).is_none());
    }

    #[test]
    fn every_counter_survives_being_packed_and_unpacked_for_both_emitters() {
        for emitter in [Emitter::Animation, Emitter::Witness] {
            for counter in (0..=u16::MAX).step_by(251).chain([u16::MAX]) {
                assert_eq!(decoded(payload(counter, emitter)), Some((counter, emitter)));
            }
        }
        // One bit wrong is never another counter.
        let bits = payload(4_711, Emitter::Witness);
        for bit in 0..25 {
            assert!(decoded(bits ^ (1 << bit)).is_none(), "bit {bit}");
        }
    }

    #[test]
    fn the_cells_are_a_quiet_zone_two_finder_rows_two_rails_and_the_bits() {
        let grid = cells(0, Emitter::Animation);
        assert!(grid[0].iter().all(|light| *light));
        assert!(grid[8].iter().all(|light| *light));
        assert!(grid.iter().all(|row| row[0] && row[8]));
        assert_eq!(grid[1][1..8], FINDER);
        assert_eq!(grid[7][1..8], FINDER);
        assert!(grid[2..7].iter().all(|row| !row[1] && !row[7]));
        // The emitter is the first data cell.
        assert!(!grid[2][2]);
        assert!(cells(0, Emitter::Witness)[2][2]);
        // The counter's lowest bit is the seventeenth data cell.
        assert_ne!(
            cells(0, Emitter::Animation)[5][3],
            cells(1, Emitter::Animation)[5][3]
        );
    }

    #[test]
    fn a_window_draws_cells_of_24_pixels_or_as_large_as_it_has_room_for() {
        assert_eq!(cell_px_for((640, 360)), Some(24));
        assert_eq!(cell_px_for((1920, 1080)), Some(24));
        assert_eq!(cell_px_for((200, 100)), Some(11));
        assert_eq!(cell_px_for((54, 54)), Some(6));
        assert_eq!(cell_px_for((53, 400)), None);
        let row = pixel_row(&cells(9, Emitter::Animation)[1], 6);
        assert_eq!(row.len(), 9 * 6 * 4);
        assert_eq!(row[..4], [0xFF, 0xFF, 0xFF, 0]);
        assert_eq!(row[24..28], [0, 0, 0, 0]);
    }

    #[test]
    fn a_marker_is_read_back_in_every_layout_at_several_scales() {
        let layouts = [
            ("BGRx", 0x00),
            ("RGBx", 0x00),
            ("Abgr8888", 0xFF),
            ("Argb8888", 0x40),
            ("Xbgr8888", 0x00),
            ("RGBA", 0xFF),
        ];
        // A cell of 24 pixels as drawn, and as an output scaled by 0.25, 0.5,
        // 0.75, 1.25, 1.5 and 2 shows it.
        let scales = [6.0, 12.0, 18.0, 24.0, 30.0, 36.0, 48.0];
        for (name, alpha) in layouts {
            let layout = PixelLayout::named(name).unwrap();
            for (index, cell) in scales.iter().enumerate() {
                let counter = 1_000 + 7 * index as u16;
                let mut screen = Screen::gray(800, 600, layout, alpha);
                screen.draw(
                    &cells(counter, Emitter::Animation),
                    (37, 53),
                    (*cell, *cell),
                );
                let reading = read(&screen.frame(), None);
                assert_eq!(
                    counter_of(reading),
                    (counter, Emitter::Animation, false),
                    "{name} at {cell}"
                );
                let Reading::Decoded {
                    place, confidence, ..
                } = reading
                else {
                    unreachable!()
                };
                // The block starts one cell in from the quiet zone's corner.
                assert!(
                    (f64::from(place.x) - (37.0 + cell)).abs() <= 1.0,
                    "{place:?}"
                );
                assert!(
                    (f64::from(place.y) - (53.0 + cell)).abs() <= 1.0,
                    "{place:?}"
                );
                assert!((f64::from(place.width) - cell * 7.0).abs() <= 2.0);
                assert_eq!(confidence, 1000);
            }
        }
    }

    #[test]
    fn a_fractional_scale_a_blur_and_a_limited_range_leave_the_counter_readable() {
        for (cell, counter) in [(7.5, 3), (16.8, 65_535), (20.4, 32_768), (31.2, 12_345)] {
            let mut screen = Screen::gray(640, 480, PixelLayout::BLUE_FIRST, 0);
            screen.draw(&cells(counter, Emitter::Witness), (11, 5), (cell, cell));
            screen.blur();
            screen.limit_range();
            let reading = read(&screen.frame(), None);
            assert_eq!(
                counter_of(reading),
                (counter, Emitter::Witness, false),
                "{cell}"
            );
            let Reading::Decoded { confidence, .. } = reading else {
                unreachable!()
            };
            // Black at 16 and white at 235 are 0.84 of the half range away.
            assert!(confidence > 700 && confidence < 900, "{confidence}");
        }
    }

    #[test]
    fn noise_in_every_byte_does_not_change_what_is_read() {
        for (seed, layout) in [
            (1, PixelLayout::BLUE_FIRST),
            (2, PixelLayout::RED_FIRST),
            (3, PixelLayout::RED_FIRST),
        ] {
            let mut screen = Screen::gray(700, 500, layout, 0xFF);
            screen.draw(&cells(40_000, Emitter::Animation), (300, 200), (24.0, 24.0));
            screen.disturb(45, seed);
            let reading = read(&screen.frame(), None);
            assert_eq!(counter_of(reading), (40_000, Emitter::Animation, false));
            let Reading::Decoded { confidence, .. } = reading else {
                unreachable!()
            };
            assert!(confidence > 500 && confidence < 1000, "{confidence}");
        }
    }

    #[test]
    fn a_marker_that_is_not_as_wide_as_high_is_still_read() {
        let mut screen = Screen::gray(640, 480, PixelLayout::BLUE_FIRST, 0);
        screen.draw(&cells(77, Emitter::Animation), (20, 20), (24.0, 30.0));
        assert_eq!(counter_of(read(&screen.frame(), None)).0, 77);
    }

    #[test]
    fn a_buffer_handed_over_upside_down_is_read_and_said_to_be_flipped() {
        let mut upright = Screen::gray(400, 300, PixelLayout::BLUE_FIRST, 0);
        upright.draw(&cells(9_001, Emitter::Witness), (40, 30), (24.0, 24.0));
        let mut flipped = Screen::gray(400, 300, PixelLayout::BLUE_FIRST, 0);
        let stride = upright.stride as usize;
        for (row, line) in upright.bytes.chunks_exact(stride).enumerate() {
            let to = (299 - row) * stride;
            flipped.bytes[to..to + stride].copy_from_slice(line);
        }
        assert_eq!(
            counter_of(read(&flipped.frame(), None)),
            (9_001, Emitter::Witness, true)
        );
    }

    #[test]
    fn a_block_whose_cells_were_changed_is_found_and_not_decodable() {
        let mut grid = cells(500, Emitter::Animation);
        grid[4][4] = !grid[4][4];
        let mut screen = Screen::gray(400, 300, PixelLayout::BLUE_FIRST, 0);
        screen.draw(&grid, (10, 10), (24.0, 24.0));
        let Reading::NotDecodable { place, confidence } = read(&screen.frame(), None) else {
            panic!("a changed cell has to fail the check value");
        };
        assert_eq!((place.x, place.y), (34, 34));
        assert_eq!(confidence, 1000);

        // A cell covered by a gray that is neither dark nor light is read as
        // one of the two, and the confidence says how nearly it was the other.
        let mut covered = Screen::gray(400, 300, PixelLayout::BLUE_FIRST, 0);
        covered.draw(&cells(500, Emitter::Animation), (10, 10), (24.0, 24.0));
        for y in 0..24 {
            for x in 0..24 {
                covered.put(10 + 3 * 24 + x, 10 + 3 * 24 + y, 120);
            }
        }
        match read(&covered.frame(), None) {
            Reading::Decoded { confidence, .. } | Reading::NotDecodable { confidence, .. } => {
                assert!(confidence < 100, "{confidence}");
            }
            Reading::NotFound => panic!("the finder rows were not touched"),
        }
    }

    #[test]
    fn a_screen_with_no_marker_gives_none_whatever_is_on_it() {
        let plain = Screen::gray(640, 480, PixelLayout::BLUE_FIRST, 0);
        assert_eq!(read(&plain.frame(), None), Reading::NotFound);

        // Stripes whose runs have the finder's lengths in every row, and
        // that go on far past the height a block of that width has.
        let mut stripes = Screen::gray(640, 480, PixelLayout::BLUE_FIRST, 0);
        let light = [true, false, true, false, false, false, true, false];
        for y in 0..480 {
            for x in 0..640u32 {
                let cell = (x / 12 % 8) as usize;
                stripes.put(x, y, if light[cell] { 255 } else { 0 });
            }
        }
        assert_eq!(read(&stripes.frame(), None), Reading::NotFound);

        let mut noise = Screen::gray(320, 240, PixelLayout::RED_FIRST, 0);
        noise.disturb(255, 9);
        assert_eq!(read(&noise.frame(), None), Reading::NotFound);
    }

    #[test]
    fn the_place_of_the_last_buffer_is_read_first_and_a_moved_window_is_searched_for() {
        let mut screen = Screen::gray(640, 480, PixelLayout::BLUE_FIRST, 0);
        screen.draw(&cells(10, Emitter::Animation), (100, 100), (24.0, 24.0));
        let Reading::Decoded { place, .. } = read(&screen.frame(), None) else {
            panic!("the first buffer is read");
        };

        let mut next = Screen::gray(640, 480, PixelLayout::BLUE_FIRST, 0);
        next.draw(&cells(11, Emitter::Animation), (100, 100), (24.0, 24.0));
        assert_eq!(counter_of(read(&next.frame(), Some(place))).0, 11);
        assert_eq!(
            read_at(&next.frame(), place),
            Some(read(&next.frame(), None))
        );
        // A place with no marker's frame in it is no reading at all.
        let elsewhere = Place { x: 400, ..place };
        assert_eq!(read_at(&next.frame(), elsewhere), None);

        let mut moved = Screen::gray(640, 480, PixelLayout::BLUE_FIRST, 0);
        moved.draw(&cells(12, Emitter::Animation), (300, 220), (24.0, 24.0));
        let Reading::Decoded {
            counter,
            place: found,
            ..
        } = read(&moved.frame(), Some(place))
        else {
            panic!("a window that moved is found again");
        };
        assert_eq!(counter, 12);
        assert_eq!((found.x, found.y), (324, 244));
    }

    #[test]
    fn bytes_that_do_not_hold_the_geometry_named_are_never_read_past() {
        let screen = Screen::gray(64, 64, PixelLayout::BLUE_FIRST, 0);
        let mut frame = screen.frame();
        assert!(frame.is_whole());
        frame.height = 65;
        assert!(!frame.is_whole());
        assert_eq!(read(&frame, None), Reading::NotFound);
        frame.height = 64;
        frame.stride = 100;
        assert!(!frame.is_whole());
        frame.bytes = &[];
        assert_eq!(read(&frame, None), Reading::NotFound);
    }

    #[test]
    fn a_format_the_reader_does_not_know_has_no_layout() {
        assert_eq!(
            PixelLayout::named("Xrgb8888"),
            Some(PixelLayout::BLUE_FIRST)
        );
        assert_eq!(PixelLayout::named("RGBA"), Some(PixelLayout::RED_FIRST));
        assert_eq!(PixelLayout::named("Xrgb2101010"), None);
        assert_eq!(PixelLayout::named("NV12"), None);
        assert_eq!(Emitter::Animation.label(), "animation");
        assert_eq!(Emitter::Witness.label(), "witness");
    }
}
