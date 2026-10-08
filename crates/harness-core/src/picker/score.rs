//! Picker step 3: score every candidate and pick the best that fits.
use super::{Classification, Pick, PickContext, PickError};

/// Best model for this classification on this machine. Never returns a model
/// that does not fit. Sets context length and thinking mode.
pub fn pick(cls: &Classification, ctx: &PickContext) -> Result<Pick, PickError> {
    let _ = (cls, ctx);
    todo!("picker::score::pick")
}

/// The model to set up on first launch (what a typical chat on this machine
/// should use). Ignores what is installed: this is what we download.
pub fn default_model(ctx: &PickContext) -> Result<Pick, PickError> {
    let _ = ctx;
    todo!("picker::score::default_model")
}
