//! The controller's view of the network self-test: one implementation lives in the broker crate, and this module
//! re-exports it for the controller and the CLI and maps its verdict into this crate's preflight complaint.

pub use holosmith_broker::selftest::*;

use crate::preflight::{Check, Complaint};

/// The preflight complaint a failed self-test contributes.
///
/// Only [`Outcome::Failed`] does: a proven leak must stop the server, and an unmeasured machine must not. The trait
/// exists because the outcome type lives in the broker crate, which must not depend on the controller's preflight.
pub trait OutcomeComplaint {
    fn complaint(&self) -> Option<Complaint>;
}

impl OutcomeComplaint for Outcome {
    fn complaint(&self) -> Option<Complaint> {
        match self {
            Self::Failed(sentence) => Some(Complaint {
                check: Check::Network,
                sentence: sentence.clone(),
            }),
            Self::Passed | Self::Unknown(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_failed_self_test_is_a_complaint() {
        assert!(Outcome::Passed.complaint().is_none());
        assert!(
            Outcome::Unknown("no image".to_string())
                .complaint()
                .is_none()
        );
        let complaint = Outcome::Failed("a leak".to_string())
            .complaint()
            .expect("a leak refuses the boot");
        assert_eq!(complaint.check, Check::Network);
        assert_eq!(complaint.sentence, "a leak");
    }
}
