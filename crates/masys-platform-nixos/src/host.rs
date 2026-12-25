//! Where this adapter looks: a root directory and a snapshot of the few
//! environment variables it reads.
//!
//! Every path in this crate used to be an absolute literal and every
//! environment read an inline `std::env::var_os`, so the policies in
//! `DeclarativeService` - which absence is an answer, which failure is an
//! error - could only be exercised on a real NixOS host. On Debian CI the
//! tests that did try looped over nothing.
//!
//! [`Host::real`] is `/` and the process environment, so production
//! behaviour is the same as it was. A test builds a tempdir tree with
//! [`Host::at`] and gets the real `canonicalize`, `read_link` and
//! `read_dir` semantics the policies depend on, which an in-memory fake
//! would have to imitate.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The environment variables this adapter reads, and nothing else.
const VARS: [&str; 4] = ["HOME", "PATH", "NH_FLAKE", "FLAKE"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    root: PathBuf,
    env: HashMap<&'static str, OsString>,
}

impl Host {
    /// This machine: `/` and the process environment as it is now.
    pub fn real() -> Self {
        Self {
            root: PathBuf::from("/"),
            env: VARS
                .into_iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (name, value)))
                .collect(),
        }
    }

    /// A host rooted at `root`, with no environment set. Add what a test
    /// needs with [`Host::with_var`]; an unset variable is the interesting
    /// case here, not the default to paper over.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            env: HashMap::new(),
        }
    }

    /// `name` set to `value`. Only the variables in `VARS` are ever read.
    pub fn with_var(mut self, name: &'static str, value: impl Into<OsString>) -> Self {
        self.env.insert(name, value.into());
        self
    }

    /// An environment variable, or `None` if it is unset.
    pub fn var(&self, name: &str) -> Option<&OsString> {
        self.env.get(name)
    }

    /// `path` as seen from this host: an absolute path is re-rooted under
    /// [`Host::at`]'s directory and a relative one is left alone.
    ///
    /// The relative case is deliberate. A relative `HOME` or `PATH` entry
    /// is probed against the working directory, which is the behaviour the
    /// callers' comments already guard against rather than rely on;
    /// re-rooting it would quietly turn it into a different path.
    pub fn path(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = path.as_ref();
        match path.strip_prefix("/") {
            Ok(relative) => self.root.join(relative),
            Err(_) => path.to_path_buf(),
        }
    }
}
