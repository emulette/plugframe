//! A single-producer, single-consumer ring through which the audio thread hands blocks to a worker thread, for a
//! plugin that does its work off the audio thread, as a meter does: a ring of headers, each the plugin's own `H` with
//! the block's frame count, and a ring of interleaved samples, both allocated as the ring is made. A block's samples go
//! in before its header, so a header read always finds its samples. Both are written through once as they are
//! allocated, so that their memory is mapped then rather than page by page as the audio thread first writes them.
//!
//! `queue` is the same without samples: records of the plugin's own, as a level measured each millisecond.

use std::iter;

use rtrb::{Consumer, Producer, RingBuffer};

/// The fewest frames blocks are taken to hold on average: the header ring has room for a header for every this many
/// frames the sample ring holds. A header may be far larger than a frame, so that one for each frame, which blocks of
/// any length would need, could take many times the samples' memory.
const MIN_AVERAGE_FRAMES: usize = 32;

/// A ring of `channels` channels holding at least two blocks of `max_frames`, and at least `frames` frames in blocks
/// of 32 frames or more on average.
///
/// It has room for one block for every 32 frames it holds, so that shorter blocks fill it sooner: of 16 frames each,
/// with half of `frames`. For a plugin that must hold as long in such blocks, ask for as many times the frames.
///
/// # Panics
///
/// Where the samples would not fit in memory, as an allocation that fails does; `Setup::max_frames` is at most 65,536
/// frames, so the frames a plugin asks for, and its channels, bound it.
pub fn ring<H: Copy + Default>(
    channels: usize,
    frames: usize,
    max_frames: usize,
) -> (Writer<H>, Reader<H>) {
    let frames = frames.max(max_frames.saturating_mul(2)).max(1);
    // Two at least, for the two blocks of `max_frames`, however short.
    let headers = (frames / MIN_AVERAGE_FRAMES + 1).max(2);
    let (mut headers_in, mut headers_out) = RingBuffer::new(headers);
    let (mut samples_in, mut samples_out) = RingBuffer::new(frames.saturating_mul(channels.max(1)));
    write_through(&mut headers_in, &mut headers_out, (H::default(), 0));
    write_through(&mut samples_in, &mut samples_out, 0.0);
    (
        Writer {
            headers: headers_in,
            samples: samples_in,
            channels,
        },
        Reader {
            headers: headers_out,
            samples: samples_out,
            channels,
        },
    )
}

/// Fills a new ring with `value` and empties it again.
fn write_through<T: Copy>(writer: &mut Producer<T>, reader: &mut Consumer<T>, value: T) {
    let slots = writer.slots();
    writer
        .write_chunk_uninit(slots)
        .expect("a new ring has room for every slot")
        .fill_from_iter(iter::repeat(value));
    reader
        .read_chunk(slots)
        .expect("a new ring has room for every slot")
        .commit_all();
}

/// The audio thread's end. It neither allocates nor blocks.
pub struct Writer<H> {
    headers: Producer<(H, usize)>,
    samples: Producer<f32>,
    channels: usize,
}

impl<H: Copy> Writer<H> {
    /// The channels of each frame.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Whether a block of `frames` frames fits now: there is room for its samples, and for one more block.
    pub fn fits(&self, frames: usize) -> bool {
        self.headers.slots() >= 1 && self.samples.slots() >= frames * self.channels
    }

    /// Writes a block that fits, its header and its channels, interleaved; whether it fit. A block of another channel
    /// count than the ring's, or whose channels are not all as long, is not written.
    #[must_use = "a block that is not written is dropped"]
    #[expect(
        clippy::missing_panics_doc,
        reason = "`fits` said that both queues have room"
    )]
    pub fn write(&mut self, header: H, channels: &[&[f32]]) -> bool {
        let frames = channels.first().map_or(0, |channel| channel.len());
        if channels.len() != self.channels
            || channels.iter().any(|channel| channel.len() != frames)
            || !self.fits(frames)
        {
            return false;
        }
        let chunk = self
            .samples
            .write_chunk_uninit(frames * self.channels)
            .expect("a block is written only when it fits");
        let interleaved =
            (0..frames).flat_map(|frame| channels.iter().map(move |channel| channel[frame]));
        chunk.fill_from_iter(interleaved);
        self.headers
            .push((header, frames))
            .expect("a block is written only when it fits");
        true
    }
}

/// The worker thread's end.
pub struct Reader<H> {
    headers: Consumer<(H, usize)>,
    samples: Consumer<f32>,
    channels: usize,
}

impl<H: Copy> Reader<H> {
    /// The blocks in the ring now.
    pub fn pending(&self) -> usize {
        self.headers.slots()
    }

    /// The next block's header and frame count, its interleaved samples copied into `samples`; `None` when the ring is
    /// empty.
    #[expect(
        clippy::missing_panics_doc,
        reason = "a header is pushed after its samples"
    )]
    pub fn read(&mut self, samples: &mut Vec<f32>) -> Option<(H, usize)> {
        let (header, frames) = self.headers.pop().ok()?;
        let chunk = self
            .samples
            .read_chunk(frames * self.channels)
            .expect("a block's samples are written before its header");
        let (first, second) = chunk.as_slices();
        samples.clear();
        samples.extend_from_slice(first);
        samples.extend_from_slice(second);
        chunk.commit_all();
        Some((header, frames))
    }
}

/// A queue of at least `capacity` records of the plugin's own `R`, without samples, for what the audio thread
/// measures rather than hands on, as a level each millisecond; allocated and written through as it is made.
pub fn queue<R: Copy + Default>(capacity: usize) -> (QueueWriter<R>, QueueReader<R>) {
    let (mut writer, mut reader) = RingBuffer::new(capacity.max(1));
    write_through(&mut writer, &mut reader, R::default());
    (QueueWriter(writer), QueueReader(reader))
}

/// The audio thread's end of a queue. It neither allocates nor blocks.
pub struct QueueWriter<R>(Producer<R>);

impl<R> QueueWriter<R> {
    /// Adds `record`; whether there was room for it.
    pub fn push(&mut self, record: R) -> bool {
        self.0.push(record).is_ok()
    }

    /// The records there is room for now.
    pub fn room(&self) -> usize {
        self.0.slots()
    }
}

/// The worker thread's end of a queue.
pub struct QueueReader<R>(Consumer<R>);

impl<R> QueueReader<R> {
    /// The oldest record; `None` when the queue is empty.
    pub fn pop(&mut self) -> Option<R> {
        self.0.pop().ok()
    }

    /// The records in the queue now.
    pub fn pending(&self) -> usize {
        self.0.slots()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_come_out_in_order_and_a_full_queue_takes_no_more() {
        let (mut writer, mut reader) = queue::<(u32, f32)>(3);
        assert_eq!(writer.room(), 3);
        for at in 0..3 {
            assert!(writer.push((at, -18.0)));
        }
        assert!(!writer.push((3, -18.0)));
        assert_eq!(reader.pending(), 3);
        assert_eq!(reader.pop(), Some((0, -18.0)));
        assert!(writer.push((3, -18.0)));
        let rest: Vec<u32> = iter::from_fn(|| reader.pop()).map(|(at, _)| at).collect();
        assert_eq!(rest, [1, 2, 3]);
    }

    #[test]
    fn blocks_come_out_interleaved_with_their_headers_and_a_full_ring_takes_no_more() {
        let (mut writer, mut reader) = ring::<u32>(2, 64, 32);
        assert!(writer.write(7, &[&[1.0, 2.0], &[-1.0, -2.0]]));
        assert!(!writer.write(8, &[&[1.0]]), "a block of one channel");
        assert!(!writer.write(8, &[&[1.0, 2.0], &[-1.0]]), "a short channel");
        while writer.write(9, &[&[0.0; 32], &[0.0; 32]]) {}
        assert!(!writer.fits(32));
        let mut samples = Vec::new();
        assert_eq!(reader.read(&mut samples), Some((7, 2)));
        assert_eq!(samples, [1.0, -1.0, 2.0, -2.0]);
        assert!(reader.pending() > 0);
    }

    #[test]
    fn a_new_ring_holds_its_frames_in_blocks_of_32_and_two_of_the_most_however_short() {
        for (frames, max_frames, block, blocks) in [(320, 64, 32, 10), (0, 8, 8, 2), (0, 1, 1, 2)] {
            let (mut writer, mut reader) = ring::<u32>(1, frames, max_frames);
            let samples = vec![0.5; block];
            for at in 0..blocks {
                assert!(writer.write(at, &[&samples]), "{at} of {block} frames");
            }
            let mut read = Vec::new();
            for at in 0..blocks {
                assert_eq!(reader.read(&mut read), Some((at, block)));
            }
        }
    }
}
