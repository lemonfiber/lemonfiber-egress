//! The program beside a media server on another machine: what its command hands it.

use std::path::Path;
use std::sync::Arc;

use lemonfiber_far::calling::Far;
use lemonfiber_far::code::Code;
use lemonfiber_far::kept::Keeping;
use lemonfiber_far::wire::Runs;
use lemonfiber_far::Saying;

/// Where it keeps its key.
pub(crate) const KEPT: &str = "/key";

/// What is handed to it where it runs only once somebody signed in on its machine.
const SIGNED_IN: &str = "--signed-in";

/// What it was handed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Joining {
    /// The code.
    code: Code,
    /// When it runs.
    runs: Runs,
}

impl Joining {
    /// What `handed`, the words after its own name, says.
    ///
    /// # Errors
    ///
    /// What is wrong with it, never what it holds.
    pub(crate) fn read(handed: &[String]) -> Result<Self, String> {
        let words: Vec<&str> = handed.iter().map(String::as_str).collect();
        let (runs, code) = match words.as_slice() {
            [code] => (Runs::Always, code),
            [first, code] if *first == SIGNED_IN => (Runs::SignedIn, code),
            _ => return Err("it is handed one code, as lemonfiber shows it".to_owned()),
        };
        let code = Code::read(code)?;
        Ok(Self { code, runs })
    }

    /// What calls the stack, keeping its key in `kept` and saying what it does through
    /// `saying`.
    ///
    /// # Errors
    ///
    /// Where it cannot keep a key there, or its encryption cannot be set up.
    pub(crate) fn called(&self, kept: &Path, saying: Saying) -> Result<Arc<Far>, String> {
        let keeping = Keeping::within(kept);
        let random = lemonfiber_random::Os;
        let joined = keeping
            .join(&self.code, &random)
            .map_err(|why| format!("no key can be kept in {}: {why}", kept.display()))?;
        Far::new(
            (keeping, joined),
            (env!("CARGO_PKG_VERSION"), self.runs),
            (Arc::new(lemonfiber_outward::resolve::Lookup), &random),
            saying,
        )
        .map_err(str::to_owned)
    }
}

#[cfg(test)]
mod tests;
