//! How edits made on different devices become one state.
//!
//! Every edit is an [`Op`]: one field of one record set to a value, or the
//! record deleted, with a [`Stamp`] from the device's [`Clock`]. A
//! [`Record`] keeps, for each field, the value with the latest stamp. That
//! rule alone makes the merge independent of the order in which operations
//! arrive and of how often they arrive, so any two devices that have seen
//! the same operations show the same record.
//!
//! This crate knows nothing of tasks or recipes, of the network or of a
//! database. Server and phones both use it.

mod clock;
mod record;

pub use clock::{Clock, ClockError, MAX_DRIFT_MILLIS, Stamp, StampError};
pub use record::{Change, Op, Record};
