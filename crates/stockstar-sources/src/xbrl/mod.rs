//! A small reader for XBRL 2.1 instance files.
//!
//! It knows the XBRL structure (contexts, units, facts) but nothing about any
//! country's tags. Files are treated as untrusted: a DOCTYPE or a custom
//! entity ends the import, and the number and depth of elements is limited.

mod instance;
mod tree;

pub use instance::{Context, Fact, Instance, Unit};
pub use tree::XbrlError;
pub(crate) use tree::{Node, visit_children};
