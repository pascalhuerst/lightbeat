//! Remote layers: a guest's Effect Stack image travels to the host, where a
//! Remote Layer node shows it as one more layer of one of the host's stacks.
//! See CLAUDE.md section 3h.
//!
//! - `frame`: the binary message, defined once.
//! - `hub`: the latest frame of every layer of every guest (host side).
//! - `session`: one guest's thread on the host.
//! - `sender`: the guest's thread, connecting to one host.

pub mod frame;
pub mod hub;
pub mod sender;
pub mod session;

#[cfg(test)]
mod tests;
