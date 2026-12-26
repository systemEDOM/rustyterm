//! Dedicated terminal worker thread for one pane.
//!
//! The worker exclusively owns a [`rustyterm_terminal::Terminal`]. SSH output is
//! fed through a bounded command channel (backpressure instead of dropping
//! bytes); the latest complete [`TerminalSnapshot`] is published through a
//! `watch` channel (intermediate frames are overwritten, never queued); input
//! bytes produced by key/paste encoding and terminal replies are emitted on a
//! bounded event channel. The UI thread never parses terminal output.

use std::sync::Arc;
use std::thread;

use rustyterm_terminal::{
    KeyInput, MouseInput, MouseMode, Selection, Terminal, TerminalOptions, TerminalSnapshot,
};
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot, watch};

/// Capacity of the UI/app → worker command queue. A full queue applies
/// backpressure to the SSH reader task; bytes are never dropped.
pub const COMMAND_CAPACITY: usize = 256;
/// Capacity of the worker → app event queue (encoded input and terminal replies).
pub const EVENT_CAPACITY: usize = 128;
/// Maximum number of queued commands processed before publishing a snapshot.
const COALESCE_BATCH: usize = 128;
/// Maximum number of input bytes coalesced into one worker batch.
const COALESCE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Error)]
pub enum TerminalWorkerError {
    #[error("could not spawn terminal worker thread: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("terminal worker has stopped")]
    Closed,
    #[error("terminal worker command queue is busy")]
    Busy,
}

/// Commands accepted by the terminal worker.
pub enum TerminalCommand {
    /// Feed raw remote output bytes into the VTE parser.
    Feed(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
    Scroll(i32),
    ScrollPageUp,
    ScrollPageDown,
    ScrollToBottom,
    Key(KeyInput),
    Paste(String),
    Mouse(MouseInput),
    /// Extract text: if `selection` is `Some`, only that viewport range; else
    /// the visible viewport (`include_scrollback == false`) or the whole active
    /// buffer including scrollback (`true`).
    Text {
        selection: Option<Selection>,
        include_scrollback: bool,
        reply: oneshot::Sender<String>,
    },
    Shutdown,
}

/// Events emitted by the terminal worker for the app/SSH layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// Bytes that must be written to the remote PTY (key input, paste, replies).
    Input(Vec<u8>),
}

/// Cloneable handle to a running terminal worker. The worker thread exits when
/// the last handle (and therefore the last command sender) is dropped.
#[derive(Clone)]
pub struct TerminalWorker {
    pub id: u64,
    commands: mpsc::Sender<TerminalCommand>,
    snapshots: watch::Receiver<Arc<TerminalSnapshot>>,
    events: Arc<AsyncMutex<mpsc::Receiver<TerminalEvent>>>,
}

impl TerminalWorker {
    /// Spawns a worker with the given dimensions and scrollback cap.
    pub fn spawn(
        cols: u16,
        rows: u16,
        scrollback_lines: usize,
    ) -> Result<Self, TerminalWorkerError> {
        let (commands, command_rx) = mpsc::channel(COMMAND_CAPACITY);
        let (events_tx, events) = mpsc::channel(EVENT_CAPACITY);
        let placeholder = Arc::new(TerminalSnapshot {
            cols,
            rows,
            lines: Vec::new(),
            cursor: None,
            title: String::new(),
            alt_screen: false,
            bracketed_paste: false,
            application_cursor: false,
            mouse_mode: MouseMode::None,
            mouse_sgr: false,
            display_offset: 0,
            scrollback_len: 0,
        });
        let (snapshot_tx, snapshots) = watch::channel(placeholder);
        let id = next_worker_id();
        let thread_name = format!("rustyterm-term-{id}");
        thread::Builder::new().name(thread_name).spawn(move || {
            worker_main(
                cols,
                rows,
                scrollback_lines,
                command_rx,
                events_tx,
                snapshot_tx,
            )
        })?;
        Ok(Self {
            id,
            commands,
            snapshots,
            events: Arc::new(AsyncMutex::new(events)),
        })
    }

    /// Queues raw output bytes, waiting for room (never drops bytes).
    pub async fn feed(&self, bytes: Vec<u8>) -> Result<(), TerminalWorkerError> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.commands
            .send(TerminalCommand::Feed(bytes))
            .await
            .map_err(|_| TerminalWorkerError::Closed)
    }

    /// Non-blocking feed for batch producers that already hold a bounded amount.
    pub fn try_feed(&self, bytes: Vec<u8>) -> Result<(), TerminalWorkerError> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.commands
            .try_send(TerminalCommand::Feed(bytes))
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => TerminalWorkerError::Busy,
                mpsc::error::TrySendError::Closed(_) => TerminalWorkerError::Closed,
            })
    }

    /// Requests a resize; coalesced with surrounding output.
    pub async fn resize(&self, cols: u16, rows: u16) -> Result<(), TerminalWorkerError> {
        self.send(TerminalCommand::Resize { cols, rows }).await
    }

    /// Sends a scroll command. Positive delta scrolls up into history.
    pub fn scroll_try(&self, delta: i32) -> Result<(), TerminalWorkerError> {
        self.try_send(TerminalCommand::Scroll(delta))
    }

    pub fn scroll_page_up(&self) -> Result<(), TerminalWorkerError> {
        self.try_send(TerminalCommand::ScrollPageUp)
    }

    pub fn scroll_page_down(&self) -> Result<(), TerminalWorkerError> {
        self.try_send(TerminalCommand::ScrollPageDown)
    }

    pub fn scroll_to_bottom(&self) -> Result<(), TerminalWorkerError> {
        self.try_send(TerminalCommand::ScrollToBottom)
    }

    /// Encodes a key with the terminal's current modes and emits bytes via events.
    pub async fn send_key(&self, input: KeyInput) -> Result<(), TerminalWorkerError> {
        self.send(TerminalCommand::Key(input)).await
    }

    /// Non-blocking key enqueue. Using this from a single caller preserves
    /// keystroke order (spawning one task per key does not, on a multi-thread runtime).
    pub fn try_send_key(&self, input: KeyInput) -> Result<(), TerminalWorkerError> {
        self.try_send(TerminalCommand::Key(input))
    }

    /// Encodes pasted text (respecting bracketed paste) and emits bytes.
    pub async fn paste(&self, text: String) -> Result<(), TerminalWorkerError> {
        self.send(TerminalCommand::Paste(text)).await
    }

    /// Non-blocking paste enqueue (ordered with [`Self::try_send_key`]).
    pub fn try_send_paste(&self, text: String) -> Result<(), TerminalWorkerError> {
        self.try_send(TerminalCommand::Paste(text))
    }

    /// Encodes a mouse event with the terminal's current mouse mode and emits bytes.
    pub fn send_mouse_try(&self, input: MouseInput) -> Result<(), TerminalWorkerError> {
        self.try_send(TerminalCommand::Mouse(input))
    }

    /// Latest complete snapshot; cheap to clone (Arc).
    #[must_use]
    pub fn snapshot(&self) -> Arc<TerminalSnapshot> {
        Arc::clone(&self.snapshots.borrow())
    }

    /// Subscribes to snapshot updates (only the latest value is retained).
    #[must_use]
    pub fn snapshots(&self) -> watch::Receiver<Arc<TerminalSnapshot>> {
        self.snapshots.clone()
    }

    /// Receives the next event produced by the worker.
    pub async fn next_event(&self) -> Option<TerminalEvent> {
        self.events.lock().await.recv().await
    }

    /// Non-blocking event poll; returns `None` if no event is ready right now.
    pub fn try_next_event(&self) -> Option<TerminalEvent> {
        self.events.try_lock().ok()?.try_recv().ok()
    }

    /// Discards encoded input/replies left over from a previous SSH session.
    /// The new pane pump calls this before forwarding anything, so keystrokes
    /// typed while disconnected can never be replayed to the next session.
    pub async fn drain_pending_events(&self) -> usize {
        let mut events = self.events.lock().await;
        let mut drained = 0;
        while events.try_recv().is_ok() {
            drained += 1;
        }
        drained
    }

    /// Copies visible viewport text.
    pub async fn copy_visible(&self) -> Result<String, TerminalWorkerError> {
        self.copy_text(None, false).await
    }

    /// Copies the whole active buffer including retained scrollback.
    pub async fn copy_all(&self) -> Result<String, TerminalWorkerError> {
        self.copy_text(None, true).await
    }

    /// Copies text for a viewport selection.
    pub async fn copy_selection(
        &self,
        selection: Selection,
    ) -> Result<String, TerminalWorkerError> {
        self.copy_text(Some(selection), false).await
    }

    async fn copy_text(
        &self,
        selection: Option<Selection>,
        include_scrollback: bool,
    ) -> Result<String, TerminalWorkerError> {
        let (reply, response) = oneshot::channel();
        self.send(TerminalCommand::Text {
            selection,
            include_scrollback,
            reply,
        })
        .await?;
        response.await.map_err(|_| TerminalWorkerError::Closed)
    }

    async fn send(&self, command: TerminalCommand) -> Result<(), TerminalWorkerError> {
        self.commands
            .send(command)
            .await
            .map_err(|_| TerminalWorkerError::Closed)
    }

    fn try_send(&self, command: TerminalCommand) -> Result<(), TerminalWorkerError> {
        self.commands.try_send(command).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => TerminalWorkerError::Busy,
            mpsc::error::TrySendError::Closed(_) => TerminalWorkerError::Closed,
        })
    }
}

fn worker_main(
    cols: u16,
    rows: u16,
    scrollback_lines: usize,
    mut command_rx: mpsc::Receiver<TerminalCommand>,
    events_tx: mpsc::Sender<TerminalEvent>,
    snapshot_tx: watch::Sender<Arc<TerminalSnapshot>>,
) {
    let mut term = Terminal::new(
        cols,
        rows,
        TerminalOptions::with_scrollback(scrollback_lines),
    );
    snapshot_tx.send_replace(Arc::new(term.snapshot()));
    let mut dirty = false;

    'outer: while let Some(first) = block_on_recv(&mut command_rx) {
        let mut processed = 0usize;
        let mut fed_bytes = 0usize;
        let mut pending = Some(first);

        loop {
            let Some(command) = pending.take().or_else(|| command_rx.try_recv().ok()) else {
                break;
            };
            match command {
                TerminalCommand::Feed(bytes) => {
                    fed_bytes = fed_bytes.saturating_add(bytes.len());
                    term.feed(&bytes);
                    dirty = true;
                }
                TerminalCommand::Resize { cols, rows } => {
                    term.resize(cols, rows);
                    dirty = true;
                }
                TerminalCommand::Scroll(delta) => {
                    term.scroll(delta);
                    dirty = true;
                }
                TerminalCommand::ScrollPageUp => {
                    term.scroll_page_up();
                    dirty = true;
                }
                TerminalCommand::ScrollPageDown => {
                    term.scroll_page_down();
                    dirty = true;
                }
                TerminalCommand::ScrollToBottom => {
                    term.scroll_to_bottom();
                    dirty = true;
                }
                TerminalCommand::Key(input) => {
                    if let Some(bytes) = term.encode_key(&input) {
                        emit_input(&events_tx, bytes);
                    }
                }
                TerminalCommand::Paste(text) => {
                    let bytes = term.encode_paste(&text);
                    emit_input(&events_tx, bytes);
                }
                TerminalCommand::Mouse(input) => {
                    if let Some(bytes) = term.encode_mouse(&input) {
                        emit_input(&events_tx, bytes);
                    }
                }
                TerminalCommand::Text {
                    selection,
                    include_scrollback,
                    reply,
                } => {
                    let text = match selection {
                        Some(selection) => term.selection_text(selection),
                        None if include_scrollback => term.select_all_text(),
                        None => term.visible_text(),
                    };
                    let _ = reply.send(text);
                }
                TerminalCommand::Shutdown => break 'outer,
            }

            // Protocol replies (device attributes, cursor position, ...) must be
            // sent back to the remote PTY.
            let replies = term.take_replies();
            if !replies.is_empty() {
                emit_input(&events_tx, replies);
            }

            processed += 1;
            if processed >= COALESCE_BATCH || fed_bytes >= COALESCE_BYTES {
                break;
            }
        }

        if dirty {
            snapshot_tx.send_replace(Arc::new(term.snapshot()));
            dirty = false;
        }
        if command_rx.is_closed() {
            break;
        }
    }
}

fn emit_input(events_tx: &mpsc::Sender<TerminalEvent>, bytes: Vec<u8>) {
    if bytes.is_empty() {
        return;
    }
    // Input encoding happens on the worker; bounded blocking send applies
    // backpressure if the consumer is slow rather than losing keystrokes.
    let _ = events_tx.blocking_send(TerminalEvent::Input(bytes));
}

/// Blocks the dedicated worker thread on the async receiver without needing a
/// Tokio runtime on that thread.
fn block_on_recv(rx: &mut mpsc::Receiver<TerminalCommand>) -> Option<TerminalCommand> {
    // `blocking_recv` is provided by tokio's mpsc receiver specifically for
    // non-async threads and panics only when called inside an async runtime.
    rx.blocking_recv()
}

fn next_worker_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyterm_terminal::{Key, Modifiers};
    use std::time::Duration;

    fn visible_text(snapshot: &TerminalSnapshot) -> String {
        snapshot
            .lines
            .iter()
            .map(|line| {
                let mut text = String::new();
                for span in &line.spans {
                    text.push_str(&span.text);
                }
                text.trim_end().to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    async fn wait_for_snapshot<F>(worker: &TerminalWorker, predicate: F) -> Arc<TerminalSnapshot>
    where
        F: Fn(&TerminalSnapshot) -> bool,
    {
        let mut rx = worker.snapshots();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let snap = Arc::clone(&rx.borrow_and_update());
            if predicate(&snap) {
                return snap;
            }
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !left.is_zero(),
                "timed out waiting for snapshot: {:?}",
                visible_text(&snap)
            );
            let _ = tokio::time::timeout(left, rx.changed()).await;
        }
    }

    #[tokio::test]
    async fn feed_publishes_complete_snapshot() {
        let worker = TerminalWorker::spawn(20, 3, 1000).expect("worker");
        worker
            .feed(b"hello \x1b[1;31mworld\x1b[0m".to_vec())
            .await
            .expect("feed");
        let snap = wait_for_snapshot(&worker, |s| visible_text(s).contains("hello world")).await;
        assert_eq!(snap.cols, 20);
        assert_eq!(snap.rows, 3);
    }

    #[tokio::test]
    async fn key_paste_and_query_replies_are_emitted() {
        let worker = TerminalWorker::spawn(40, 5, 100).expect("worker");
        worker
            .send_key(KeyInput::char('c').with_mods(Modifiers::CTRL))
            .await
            .expect("key");
        let event = tokio::time::timeout(Duration::from_secs(5), worker.next_event())
            .await
            .expect("timeout")
            .expect("event");
        assert_eq!(event, TerminalEvent::Input(vec![0x03]));

        worker.paste("echo hi".into()).await.expect("paste");
        let event = tokio::time::timeout(Duration::from_secs(5), worker.next_event())
            .await
            .expect("timeout")
            .expect("event");
        assert_eq!(event, TerminalEvent::Input(b"echo hi".to_vec()));

        // Cursor position report: DSR 6n produces an immediate encoded reply.
        worker.feed(b"\x1b[6n".to_vec()).await.expect("feed");
        let reply = tokio::time::timeout(Duration::from_secs(5), async {
            match worker.next_event().await {
                Some(TerminalEvent::Input(bytes)) => bytes,
                None => panic!("worker closed"),
            }
        })
        .await
        .expect("timeout");
        assert!(
            reply.starts_with(b"\x1b[") && reply.ends_with(b"R"),
            "reply: {reply:?}"
        );

        worker.send_key(KeyInput::key(Key::Up)).await.expect("key");
        let up = tokio::time::timeout(Duration::from_secs(5), worker.next_event())
            .await
            .expect("timeout")
            .expect("event");
        assert_eq!(up, TerminalEvent::Input(b"\x1b[A".to_vec()));
    }

    #[tokio::test]
    async fn resize_scroll_and_text_extraction() {
        let worker = TerminalWorker::spawn(40, 4, 100).expect("worker");
        worker
            .feed(b"line0\r\nline1\r\nline2\r\nline3\r\nline4\r\nline5".to_vec())
            .await
            .expect("feed");
        wait_for_snapshot(&worker, |s| visible_text(s).contains("line5")).await;
        let all = worker.copy_all().await.expect("copy");
        assert!(all.contains("line0") && all.contains("line5"));
        worker.scroll_try(2).expect("scroll");
        wait_for_snapshot(&worker, |s| s.display_offset > 0).await;
        worker.resize(10, 2).await.expect("resize");
        let snap = wait_for_snapshot(&worker, |s| s.cols == 10 && s.rows == 2).await;
        assert_eq!(snap.lines.len(), 2);
    }

    #[tokio::test]
    async fn bracketed_paste_mode_wraps_pasted_text() {
        let worker = TerminalWorker::spawn(40, 4, 100).expect("worker");
        worker.feed(b"\x1b[?2004h".to_vec()).await.expect("feed");
        wait_for_snapshot(&worker, |s| s.bracketed_paste).await;
        worker.paste("a\nb".into()).await.expect("paste");
        let event = tokio::time::timeout(Duration::from_secs(5), worker.next_event())
            .await
            .expect("timeout")
            .expect("event");
        assert_eq!(
            event,
            TerminalEvent::Input(b"\x1b[200~a\rb\x1b[201~".to_vec())
        );
    }

    #[tokio::test]
    async fn burst_output_is_not_dropped_and_worker_shuts_down() {
        let worker = TerminalWorker::spawn(200, 30, 2000).expect("worker");
        for i in 0..300 {
            let mut chunk = format!("chunk-{i:04}\r\n").into_bytes();
            chunk.extend_from_slice(&vec![b'x'; 1024]);
            chunk.extend_from_slice(b"\r\n");
            worker.feed(chunk).await.expect("feed");
        }
        worker.feed(b"FINAL-MARKER".to_vec()).await.expect("final");
        let snap = wait_for_snapshot(&worker, |s| visible_text(s).contains("FINAL-MARKER")).await;
        assert!(visible_text(&snap).contains("FINAL-MARKER"));
        let all = worker.copy_all().await.expect("copy all");
        assert!(all.len() > 300 * 1000);
        drop(worker);
    }
}
