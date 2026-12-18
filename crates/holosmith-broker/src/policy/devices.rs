//! Logical device names and the machine's approved host bindings.
//!
//! The catalog and its filesystem adapter live in `holosmith_core::device`; this module re-exports them under the
//! broker policy's existing names.

pub use holosmith_core::device::{
    DeviceBinding, DeviceCatalog, DeviceFilesystem, DeviceName, HostDeviceFilesystem,
    ResolvedDevice,
};
