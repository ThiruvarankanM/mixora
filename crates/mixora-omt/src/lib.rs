//! Open Media Transport: video and sound between programs over the local network.

mod bits;
mod dct;
mod vmx;

pub use vmx::{Encoder, Look, Quality, Space, VmxError, decode};
