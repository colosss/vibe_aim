//! Controller-to-eframe transport without a second channel.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use egui::Context;

use crate::EditorInput;

/// Shared state used by the controller to publish editor input and show
/// requests. Cloning the bridge is cheap.
#[derive(Clone)]
pub struct EditorBridge {
    input: Arc<RwLock<Option<Arc<EditorInput>>>>,
    show: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    /// Monotonic count of [`Self::publish`] calls. The editor uses it to notice
    /// when an asynchronous request (for example a file dialog) has resolved.
    publish_generation: Arc<AtomicU64>,
    ctx: Context,
}

impl EditorBridge {
    pub fn new(ctx: Context) -> Self {
        Self {
            input: Arc::new(RwLock::new(None)),
            show: Arc::new(AtomicBool::new(false)),
            quit: Arc::new(AtomicBool::new(false)),
            publish_generation: Arc::new(AtomicU64::new(0)),
            ctx,
        }
    }

    /// Replaces the published input, marks the editor visible, and
    /// requests a repaint. Poisoned locks are recovered, not panicked on.
    /// The write lock is released before requesting the repaint.
    pub fn publish(&self, input: EditorInput) {
        {
            let mut guard = match self.input.write() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            *guard = Some(Arc::new(input));
        }
        self.show.store(true, Ordering::SeqCst);
        self.publish_generation.fetch_add(1, Ordering::SeqCst);
        self.ctx.request_repaint();
    }

    /// Returns the number of publishes so far. It only increases, so a caller
    /// can compare a stored value against the current one to detect publishes.
    pub fn publish_generation(&self) -> u64 {
        self.publish_generation.load(Ordering::SeqCst)
    }

    /// Returns and clears the pending show request. Only [`Self::publish`]
    /// sets it, so a `true` result means input has been published.
    pub fn take_show(&self) -> bool {
        self.show.swap(false, Ordering::SeqCst)
    }

    /// Returns the latest published input, or `None` if the controller has
    /// not published yet. Never panics; poisoned locks are recovered.
    pub fn snapshot(&self) -> Option<Arc<EditorInput>> {
        let guard = match self.input.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.as_ref().map(Arc::clone)
    }

    /// Signals that the process is shutting down, so a window-close request
    /// must be allowed through instead of being turned into "hide editor".
    ///
    /// The controller calls this from its `QuitRequested` path; the editor then
    /// sends `ViewportCommand::Close` itself. If the controller never calls it,
    /// the platform shutdown fallback still terminates the process.
    pub fn request_quit(&self) {
        self.quit.store(true, Ordering::SeqCst);
        self.ctx.request_repaint();
    }

    /// Returns and clears the pending quit request.
    pub fn take_quit(&self) -> bool {
        self.quit.swap(false, Ordering::SeqCst)
    }
}
