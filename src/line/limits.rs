//! How much the line carries and holds at once, and how long it waits.

use std::time::Duration;

/// The most requests carried at once from both ports, each over one connection to the server.
pub(crate) const AT_ONCE: usize = 128;

/// The most of them one client holds, so that no single one keeps everybody else out.
pub(crate) const EACH: usize = AT_ONCE / 2;

/// The most connections past those carried that wait their turn, as the posters of one page
/// do that are asked for all at once.
pub(crate) const WAITING: usize = AT_ONCE;

/// The most of those one client holds.
pub(crate) const EACH_WAITING: usize = WAITING / 2;

/// How long one waits its turn before it is told that there is none.
pub(crate) const TURN: Duration = Duration::from_secs(10);

/// The most answers carried at once in the large buffers a film needs over a distance.
pub(crate) const ROOMY: usize = 16;

/// The most of those one client holds, so that its paused films leave some to everybody else.
pub(crate) const EACH_ROOMY: usize = ROOMY * 3 / 4;

/// The most bytes a head may take.
pub(crate) const LONGEST_HEAD: usize = 16 * 1024;

/// The most header fields a head may hold.
pub(crate) const FIELDS: usize = 100;

/// How long whoever connects may take to agree the encryption and send a whole head.
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

/// How long whoever sends a body may send nothing of it while the server waits for more,
/// and the server may take nothing of what is sent to it.
pub(crate) const SILENT: Duration = Duration::from_secs(30);

/// How many bytes of a body buy whoever sends it one second more than [`SILENT`] of being
/// waited for in all, so that nobody holds a place by sending next to nothing.
pub(crate) const SLOWEST: u64 = 8 * 1024;

/// How long whoever asked may read nothing of an answer that waits for them, as somebody
/// who paused a film does.
pub(crate) const UNREAD: Duration = Duration::from_hours(4);

/// How long the server may send nothing more of an answer it began, while whoever asked reads
/// on. The beginning of an answer is waited for as long as they wait.
pub(crate) const STALLED: Duration = Duration::from_mins(5);

/// How long nobody may say anything on a websocket.
pub(crate) const IDLE: Duration = Duration::from_mins(5);

/// How many bytes make an answer a long one, as is one that does not say how long it is.
pub(crate) const LONG: u64 = 1024 * 1024;

/// The bytes the kernel is asked to hold of what every other connection receives, of which it
/// keeps twice as many: what it starts a connection with, as a connection made smaller while
/// something is on its way stands still.
pub(crate) const SMALL_RECEIVED: usize = 64 * 1024;

/// The same of what is sent on it.
pub(crate) const SMALL_SENT: usize = 16 * 1024;

/// The bytes the kernel is asked to hold of what whoever asks sends, from before they connect.
/// They stand in the stack beside the line, so nothing is on its way for long.
pub(crate) const BESIDE_RECEIVED: usize = 32 * 1024;

/// The most bytes the kernel grows each direction of a connection to the server to while a
/// long answer is carried on it, so a server at a distance is not waited for after every few bytes. The
/// container sets it, and the line does not start where it is set otherwise.
pub(crate) const GROWN: usize = 2 * 1024 * 1024;

/// The most bytes held encrypted, or not yet encrypted, of what is sent on a connection.
pub(crate) const HELD_ENCRYPTED: usize = 16 * 1024;
