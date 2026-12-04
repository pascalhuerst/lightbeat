pub mod config_json;
pub mod effects;
pub mod graph;
pub mod lanes;
pub mod mappings;
pub mod nodes;
pub mod param_spec;
pub mod probe;
pub mod promoted;
pub mod routing;
pub mod snapshots;
pub mod sync_hint;
pub mod time;
pub mod types;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

use ringbuf::traits::{Producer, Split};
use ringbuf::HeapRb;

use crate::dmx_io::{SharedDmxState, SharedObjectStore};
use crate::perf::SharedPerfStats;
use self::graph::EngineGraph;
use self::types::EngineCommand;

// ---------------------------------------------------------------------------
// Ring buffer types for lock-free command passing
// ---------------------------------------------------------------------------

pub type CommandProducer = ringbuf::HeapProd<EngineCommand>;
pub type CommandConsumer = ringbuf::HeapCons<EngineCommand>;

/// Size of the UI→engine ring buffer. Needs to accommodate the biggest burst
/// the UI can produce in a single frame — chiefly `apply_project` on
/// undo/redo, which sends a `RemoveAllNodes` + `AddNode`/`AddConnection`/
/// `LoadData` triple per node (plus recursive subgraph inner commands). 8k
/// entries is well above anything realistic; the engine drains the whole ring
/// on each 1 ms tick, so this is not about steady-state throughput but about
/// surviving burst loads.
const COMMAND_BUFFER_SIZE: usize = 8192;

// ---------------------------------------------------------------------------
// Engine handle — owned by the app, sends commands to the engine thread
// ---------------------------------------------------------------------------

pub struct EngineHandle {
    pub command_tx: CommandProducer,
    _thread: thread::JoinHandle<()>,
    /// Set by the engine thread when a tick panicked and it stopped ticking.
    stopped: Arc<AtomicBool>,
    /// Commands `send` gave up on because the ring stayed full.
    dropped: AtomicU64,
}

impl EngineHandle {
    pub fn start(
        dmx_shared: SharedDmxState,
        object_store: SharedObjectStore,
        effect_hub: effects::EffectHub,
        perf: SharedPerfStats,
        sources: mappings::sources::SourceHub,
    ) -> Self {
        let rb = HeapRb::new(COMMAND_BUFFER_SIZE);
        let (command_tx, command_rx) = rb.split();

        let stopped = Arc::new(AtomicBool::new(false));
        let thread_stopped = stopped.clone();
        let handle = thread::spawn(move || {
            let graph = EngineGraph::new(dmx_shared, object_store, effect_hub, perf, sources);
            graph.run(command_rx, thread_stopped);
        });

        Self {
            command_tx,
            _thread: handle,
            stopped,
            dropped: AtomicU64::new(0),
        }
    }

    /// False once the engine thread has stopped after a panic. The lights
    /// hold whatever they showed last.
    pub fn is_running(&self) -> bool {
        !self.stopped.load(Ordering::Relaxed)
    }

    /// How many commands were dropped so far because the ring buffer stayed
    /// full; any is a sign that UI and engine are out of step.
    pub fn dropped_commands(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Send a command to the engine thread. Retries briefly if the ring is
    /// full — the engine drains the whole buffer every 1 ms, so giving up the
    /// thread for a couple of scheduler slices recovers from transient bursts
    /// without dropping state-altering commands. Only logs if it still can't
    /// push after the retry budget (indicates the engine is stuck).
    pub fn send(&mut self, cmd: EngineCommand) {
        const MAX_SPIN: u32 = 200;
        // Nobody drains the ring any more; do not make the UI wait for it.
        if !self.is_running() {
            return;
        }
        let mut pending = cmd;
        for attempt in 0..MAX_SPIN {
            match self.command_tx.try_push(pending) {
                Ok(()) => return,
                Err(c) => {
                    pending = c;
                    if attempt < 20 {
                        std::thread::yield_now();
                    } else {
                        // Short sleep past the first few yields so we don't
                        // busy-spin if the engine is genuinely behind.
                        std::thread::sleep(std::time::Duration::from_micros(100));
                    }
                }
            }
        }
        self.dropped.fetch_add(1, Ordering::Relaxed);
        eprintln!(
            "Engine command buffer full after retry, dropping command ({} dropped so far)",
            self.dropped_commands(),
        );
    }
}
