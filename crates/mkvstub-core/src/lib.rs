//! Core of mkvstub: spec model, validation, MKV writer and reader.

mod attachments;
pub mod codec;
mod codecs;
pub mod defaults;
mod dolby_vision;
pub mod lang;
pub mod params;
pub mod read;
pub mod resolve;
#[cfg(test)]
mod schema;
pub mod spec;
pub mod tags;
pub mod write;

use thiserror::Error;

use crate::{
    resolve::{ResolveError, resolve},
    spec::Spec,
    write::{WriteError, write},
};

/// A spec that can't be built into a file.
#[derive(Debug, Error)]
pub enum BuildError {
    /// The spec is invalid.
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    /// The file couldn't be written.
    #[error(transparent)]
    Write(#[from] WriteError),
}

/// Builds the MKV file a spec describes.
pub fn build(spec: &Spec) -> Result<Vec<u8>, BuildError> {
    Ok(write(&resolve(spec)?)?)
}
