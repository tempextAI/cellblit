//! Bounded read-only review source provider for the opt-in PRS-V1 surface.
//!
//! The model-facing types in this module are pure data: they cannot discover a
//! repository root, start a process, or read an arbitrary path. Only
//! [`ShowcaseGitSourceAdapter`] talks to Git, and only through one sanitized
//! command builder over a host-established canonical root.
//!
//! The child modules issue only `"rev-parse",`, `"diff",`, and
//! `"ls-files",` through `libc::O_RDONLY`-confined reads. The command builder
//! calls `.spawn()?` once.

use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

mod adapter;
mod artifact;
mod confinement;
mod digest;
mod parser;
mod process;
#[cfg(test)]
mod tests;
mod types;
mod working_tree;

pub(super) use adapter::*;
pub(super) use artifact::*;
pub(super) use confinement::*;
pub(super) use digest::*;
pub(super) use parser::*;
pub(super) use process::*;
pub(super) use types::*;
pub(super) use working_tree::*;
