//! Coalescing of streamed model text into durable `message.delta` events.
//!
//! A provider streams many tiny chunks; writing one event row per chunk would
//! be hundreds of UPDATE+INSERT pairs a second. [`DeltaCoalescer`] is the
//! pure part: it batches text and says when a batch is due (every
//! [`FLUSH_INTERVAL`], or as soon as [`FLUSH_BYTES`] are buffered), always
//! cutting on a UTF-8 character boundary. [`pump`] is the async driver the
//! runner spawns beside each provider call: it receives chunks from the
//! provider's channel, hands due batches to a sink, and drains the channel to
//! its end so a slow or stopped sink can never stall the provider stream.
//!
//! The driver is the runner's per-turn drain point. The provider call drops
//! its sender when it returns, the channel closes, [`pump`] flushes the
//! remainder and returns, and only then does the runner persist anything
//! else for the turn, so every delta of a turn sorts before that turn's tool,
//! proposal and completion events.

use std::future::Future;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

/// How long streamed text may wait in the buffer before it is written.
pub const FLUSH_INTERVAL: Duration = Duration::from_millis(150);

/// Buffered text at or above this many bytes is written without waiting.
pub const FLUSH_BYTES: usize = 512;

/// Capacity of the provider-to-consumer channel, in chunks. A full channel
/// parks the provider call (backpressure); no chunk is ever dropped.
pub const CHANNEL_CAPACITY: usize = 64;

/// Batches streamed text. All time is a monotonic offset (`now`) supplied by
/// the caller, so the type has no clock of its own and is deterministic.
#[derive(Debug)]
pub struct DeltaCoalescer {
    buf: String,
    /// Offset of the last flush, `None` before the first one (the first text
    /// is written at once so the reader sees the answer start without delay).
    last_flush: Option<Duration>,
    interval: Duration,
    max_bytes: usize,
    stopped: bool,
}

impl DeltaCoalescer {
    pub fn new(interval: Duration, max_bytes: usize) -> Self {
        assert!(max_bytes >= 4, "a flush must hold at least one character");
        Self {
            buf: String::new(),
            last_flush: None,
            interval,
            max_bytes,
            stopped: false,
        }
    }

    fn due(&self, now: Duration) -> bool {
        self.last_flush
            .is_none_or(|t| now.saturating_sub(t) >= self.interval)
    }

    /// Remove and return every full batch (each at most `max_bytes`, cut on
    /// a character boundary) while at least `max_bytes` are buffered.
    fn take_full(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while self.buf.len() >= self.max_bytes {
            let mut cut = self.max_bytes;
            while !self.buf.is_char_boundary(cut) {
                cut -= 1;
            }
            let rest = self.buf.split_off(cut);
            out.push(std::mem::replace(&mut self.buf, rest));
        }
        out
    }

    fn take_all(&mut self) -> Option<String> {
        (!self.buf.is_empty()).then(|| std::mem::take(&mut self.buf))
    }

    /// Add a chunk and return the batches that are now due, in order. Empty
    /// chunks add nothing. Returns nothing once stopped.
    pub fn push(&mut self, chunk: &str, now: Duration) -> Vec<String> {
        if self.stopped {
            return Vec::new();
        }
        self.buf.push_str(chunk);
        let mut out = self.take_full();
        if !out.is_empty() {
            self.last_flush = Some(now);
        }
        if self.due(now) {
            if let Some(rest) = self.take_all() {
                out.push(rest);
                self.last_flush = Some(now);
            }
        }
        out
    }

    /// The batch due at `now`, if any: buffered text and a full interval
    /// since the last flush.
    pub fn tick(&mut self, now: Duration) -> Option<String> {
        if self.stopped || !self.due(now) {
            return None;
        }
        let batch = self.take_all()?;
        self.last_flush = Some(now);
        Some(batch)
    }

    /// When the buffered text becomes due, as an offset on the caller's
    /// clock. `None` while nothing is buffered or after a stop.
    pub fn next_due(&self) -> Option<Duration> {
        if self.stopped || self.buf.is_empty() {
            return None;
        }
        Some(
            self.last_flush
                .map_or(Duration::ZERO, |t| t + self.interval),
        )
    }

    /// Give up on the rest of the stream: buffered text is discarded and
    /// nothing is ever returned again.
    pub fn stop(&mut self) {
        self.stopped = true;
        self.buf.clear();
    }

    /// End of stream: return all remaining text, once. The coalescer is
    /// finished afterwards.
    pub fn finish(&mut self) -> Option<String> {
        if self.stopped {
            return None;
        }
        self.stopped = true;
        self.take_all()
    }
}

/// What the sink says after writing a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flush {
    /// Keep streaming.
    Continue,
    /// The batch was not written (the run left `running`, or the write
    /// failed). Stop writing for this turn; later text is discarded, because
    /// a gap would garble the reader's text.
    Stop,
}

/// Write `pieces` in order through `sink` unless it already refused one. A
/// refusal stops the coalescer, so it hands out nothing more.
async fn emit<F, Fut>(co: &mut DeltaCoalescer, halted: &mut bool, pieces: Vec<String>, sink: &mut F)
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Flush>,
{
    for piece in pieces {
        if *halted {
            return;
        }
        if sink(piece).await == Flush::Stop {
            *halted = true;
            co.stop();
        }
    }
}

/// Consume `rx` to its end, writing batches through `sink`. Returns when the
/// channel is closed and the final batch has been written (or discarded
/// after a stop). The channel is always read to its end, even after the sink
/// stops, so the producer never blocks on a consumer that gave up.
pub async fn pump<F, Fut>(
    mut rx: mpsc::Receiver<String>,
    interval: Duration,
    max_bytes: usize,
    mut sink: F,
) where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Flush>,
{
    let start = Instant::now();
    let mut co = DeltaCoalescer::new(interval, max_bytes);
    let mut halted = false;
    loop {
        let received = match co.next_due() {
            Some(due) => {
                let wait = due.saturating_sub(start.elapsed());
                tokio::select! {
                    chunk = rx.recv() => Some(chunk),
                    () = tokio::time::sleep(wait) => None,
                }
            }
            None => Some(rx.recv().await),
        };
        match received {
            Some(Some(chunk)) => {
                let pieces = co.push(&chunk, start.elapsed());
                emit(&mut co, &mut halted, pieces, &mut sink).await;
            }
            Some(None) => break,
            None => {
                let pieces: Vec<String> = co.tick(start.elapsed()).into_iter().collect();
                emit(&mut co, &mut halted, pieces, &mut sink).await;
            }
        }
    }
    let rest: Vec<String> = co.finish().into_iter().collect();
    emit(&mut co, &mut halted, rest, &mut sink).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::sync::{Arc, Mutex};

    const MS: Duration = Duration::from_millis(1);

    fn co() -> DeltaCoalescer {
        DeltaCoalescer::new(FLUSH_INTERVAL, FLUSH_BYTES)
    }

    #[test]
    fn first_text_is_written_at_once_then_batched_by_interval() {
        let mut c = co();
        assert_eq!(c.push("Hel", Duration::ZERO), vec!["Hel".to_string()]);
        // Inside the interval the text waits.
        assert!(c.push("lo ", 50 * MS).is_empty());
        assert!(c.push("wor", 100 * MS).is_empty());
        assert_eq!(c.next_due(), Some(FLUSH_INTERVAL));
        assert_eq!(c.tick(149 * MS), None);
        assert_eq!(c.tick(150 * MS), Some("lo wor".to_string()));
        assert_eq!(c.next_due(), None);
        assert_eq!(c.finish(), None);
    }

    #[test]
    fn a_full_buffer_is_written_without_waiting() {
        let mut c = co();
        let _ = c.push("x", Duration::ZERO);
        let out = c.push(&"y".repeat(1200), 10 * MS);
        assert_eq!(out.iter().map(String::len).collect::<Vec<_>>(), [512, 512]);
        // The 176 bytes left wait for the interval.
        assert_eq!(c.finish().map(|s| s.len()), Some(176));
    }

    #[test]
    fn cuts_never_split_a_multibyte_character() {
        let mut c = co();
        // 3-byte characters: 512 is not a multiple of 3.
        let text = "€".repeat(400);
        let out = c.push(&text, Duration::ZERO);
        assert!(out.iter().all(|p| p.len() <= 512));
        let mut all = out.concat();
        all.push_str(&c.finish().unwrap_or_default());
        assert_eq!(all, text);
    }

    #[test]
    fn stop_discards_the_buffer_and_everything_after() {
        let mut c = co();
        let _ = c.push("a", Duration::ZERO);
        assert!(c.push("b", 10 * MS).is_empty());
        c.stop();
        assert!(c.push("c", 500 * MS).is_empty());
        assert_eq!(c.tick(900 * MS), None);
        assert_eq!(c.next_due(), None);
        assert_eq!(c.finish(), None);
    }

    #[test]
    fn finish_emits_the_remainder_exactly_once() {
        let mut c = co();
        let _ = c.push("a", Duration::ZERO);
        let _ = c.push("rest", 10 * MS);
        assert_eq!(c.finish(), Some("rest".to_string()));
        assert_eq!(c.finish(), None);
        assert!(c.push("late", 900 * MS).is_empty());
    }

    // Property 3.4b: for any chunk sequence and any non-decreasing clock the
    // flushes, in order, concatenate to the input; each is non-empty, at most
    // FLUSH_BYTES and a whole number of characters; after stop() nothing more
    // is flushed; finish() returns all remaining text exactly once.
    // Validates: Requirements 3.4
    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn coalescer_preserves_text_and_bounds_each_flush(
            steps in prop::collection::vec(("\\PC{0,200}", 0u64..400, proptest::bool::ANY), 0..40),
            stop_at in proptest::option::of(0usize..40),
        ) {
            let mut c = co();
            let mut now = Duration::ZERO;
            let mut input = String::new();
            let mut flushed: Vec<String> = Vec::new();
            let mut stopped_after: Option<usize> = None;
            for (i, (chunk, advance, use_tick)) in steps.iter().enumerate() {
                if stop_at == Some(i) {
                    c.stop();
                    stopped_after = Some(flushed.len());
                }
                now += Duration::from_millis(*advance);
                if *use_tick {
                    flushed.extend(c.tick(now));
                }
                if stopped_after.is_none() {
                    input.push_str(chunk);
                }
                flushed.extend(c.push(chunk, now));
            }
            let remaining = c.finish();
            match stopped_after {
                Some(n) => {
                    // Nothing was flushed after stop(), nor by finish().
                    prop_assert_eq!(flushed.len(), n);
                    prop_assert!(remaining.is_none());
                }
                None => {
                    prop_assert_eq!(c.finish(), None);
                    flushed.extend(remaining);
                    // Everything arrived, in order, exactly once.
                    prop_assert_eq!(flushed.concat(), input);
                }
            }
            for f in &flushed {
                prop_assert!(!f.is_empty());
                prop_assert!(f.len() <= FLUSH_BYTES);
            }
        }
    }

    // A recording sink with an optional point at which it refuses.
    fn recording_sink(
        stop_after: Option<usize>,
    ) -> (
        Arc<Mutex<Vec<String>>>,
        impl FnMut(String) -> std::future::Ready<Flush>,
    ) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        (seen, move |piece: String| {
            let mut v = log.lock().unwrap();
            v.push(piece);
            std::future::ready(if Some(v.len()) == stop_after {
                Flush::Stop
            } else {
                Flush::Continue
            })
        })
    }

    #[tokio::test]
    async fn pump_writes_the_final_remainder_when_the_channel_closes() {
        let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (seen, sink) = recording_sink(None);
        let task = tokio::spawn(pump(rx, Duration::from_secs(3600), FLUSH_BYTES, sink));
        for chunk in ["Hel", "lo ", "wor", "ld"] {
            tx.send(chunk.to_string()).await.unwrap();
        }
        drop(tx);
        task.await.unwrap();
        let seen = seen.lock().unwrap();
        // The first chunk is written at once; the interval never elapses, so
        // the rest comes out together on close.
        assert_eq!(*seen, vec!["Hel".to_string(), "lo world".to_string()]);
    }

    #[tokio::test]
    async fn pump_flushes_by_timer_while_the_stream_is_idle() {
        let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (seen, sink) = recording_sink(None);
        let task = tokio::spawn(pump(rx, Duration::from_millis(20), FLUSH_BYTES, sink));
        tx.send("a".to_string()).await.unwrap();
        tx.send("b".to_string()).await.unwrap();
        // The stream stays open; the timer alone must write "b".
        for _ in 0..200 {
            if seen.lock().unwrap().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["a".to_string(), "b".to_string()]
        );
        drop(tx);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn pump_keeps_draining_after_the_sink_stops() {
        // Capacity 1: a consumer that stopped reading would park the sender.
        let (tx, rx) = mpsc::channel(1);
        let (seen, sink) = recording_sink(Some(1));
        let task = tokio::spawn(pump(rx, Duration::from_secs(3600), FLUSH_BYTES, sink));
        for i in 0..50 {
            tx.send(format!("chunk{i} ")).await.unwrap();
        }
        drop(tx);
        task.await.unwrap();
        assert_eq!(*seen.lock().unwrap(), vec!["chunk0 ".to_string()]);
    }
}
