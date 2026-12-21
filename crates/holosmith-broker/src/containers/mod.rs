//! Container run-argument composition from the shared core values.

pub mod companion;
pub mod retrospect;
pub mod session;
pub mod settings;
pub mod storage;

pub use retrospect::RetrospectContainer;
pub use session::{ImageRun, SessionContainer};
pub use settings::ContainerSettings;
