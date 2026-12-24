//! `holosmith-updater`: the updater role in an ephemeral container.
//!
//! The binary requires `--apply`. It resolves the deployment checkout's local `master`, exports that commit into a
//! scratch tree, builds the updater image before the stack, replaces the Compose stack and verifies the new controller
//! container and the controller and broker health, then records `deployment.json` or rebuilds the previous recorded
//! commit. [`Settings`] carries the mounted paths and the operator's `HOME`/`PWD`; [`Report`] and [`Deployment`] are the
//! persisted JSON shapes.

pub mod cli;
mod command;
mod config;
mod docker;
mod git;
mod log;
pub mod paths;
pub mod report;
pub mod run;

pub use cli::{Options, parse_args};
pub use paths::{DEFAULT_CONFIG, DEFAULT_DEPLOY_ROOT, DEFAULT_UPDATE_DIR};
pub use report::{Deployment, Report, Status};
pub use run::{Settings, apply};
