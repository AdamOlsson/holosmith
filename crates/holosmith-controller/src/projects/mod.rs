//! The controller's projects: project listings, project image resolution and image builds.

pub mod projectimage;

// The listing module shares its directory's name; the allow is about the path, not the design.
#[allow(clippy::module_inception)]
pub mod projects;
