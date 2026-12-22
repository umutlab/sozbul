//! Sözbul çekirdeği: ses çözme, söz tanıma, kelime zamanlama, kayıt ve dışa aktarma.
//! Arayüzden bağımsızdır.

pub mod audio;
mod error;
pub mod export;
pub mod lyrics;
pub mod model;
pub mod store;
pub mod transcribe;

pub use error::{Error, Result};
