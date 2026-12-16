//! # `openrig-nam`
//!
//! Real-time pure-Rust Neural Amp Modeler (NAM) A1 & 2026 NAM A2 inference and drift-free
//! polyphase resampling for OpenRig:
//! - **NAM inference** (`WaveNet`, `SlimmableContainer`, `LSTM`, `ConvNet`, `Linear`,
//!   `Sequential`) - zero external C++ build deps, zero audio-thread allocations.
//! - **[`resample`]**: drift-free polyphase windowed-sinc resampler (fixed latency, no
//!   allocation after construction) and the round-trip planner used around NAM models and between
//!   device rates and a fixed-rate engine.

mod arch;
mod error;
mod file;
mod json;
mod metadata;
mod model;
mod nn;
pub mod resample;
mod weights;

pub use error::{NamError, Result};
pub use file::{
    version_support, Version, VersionSupport, EARLIEST_SUPPORTED_VERSION, LATEST_SUPPORTED_VERSION,
};
pub use metadata::Metadata;
pub use model::{NamModel, DEFAULT_MAX_BLOCK, DEFAULT_SAMPLE_RATE};
