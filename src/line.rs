//! The line: it stands in the stack in place of a media server lemonfiber does not run,
//! and carries requests to that server's one address and nowhere else.

pub(crate) mod address;
mod arriving;
pub(crate) mod ask;
mod asking;
pub(crate) mod carrying;
pub(crate) mod certificate;
mod ending;
mod fields;
mod head;
pub(crate) mod health;
pub(crate) mod kernel;
pub(crate) mod limits;
pub(crate) mod places;
pub(crate) mod reaching;
mod redirect;
pub(crate) mod settings;
mod silence;
mod taking;

use std::sync::Arc;

/// What says a line in the log.
pub(crate) type Saying = Arc<dyn Fn(&str) + Send + Sync>;

#[cfg(test)]
pub(crate) mod fixtures;
