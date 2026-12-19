//! History records for the two destructive developer-environment operations. Only attempts
//! that changed or tried to change the disk are recorded; rejected requests (not installed,
//! still required, outside scope) leave no trace to explain.
use super::{
    HomebrewUninstallOutcome, HomebrewUninstallResult, PythonEnvironmentDeleteOutcome,
    PythonEnvironmentDeleteResult,
};
use crate::history::{
    HistoryService, HomebrewUninstallOperationDetails, OperationCategory, OperationDetails,
    OperationOutcome, OperationRecord, PythonEnvironmentDeleteOperationDetails,
    OPERATION_RECORD_SCHEMA_VERSION,
};

pub(super) fn homebrew_record(
    result: &HomebrewUninstallResult,
    started_at_ms: u64,
    finished_at_ms: u64,
) -> Option<OperationRecord> {
    let removed = match result.outcome {
        HomebrewUninstallOutcome::Removed => true,
        HomebrewUninstallOutcome::StillInstalled | HomebrewUninstallOutcome::Failed => false,
        HomebrewUninstallOutcome::NotInstalled | HomebrewUninstallOutcome::StillRequired => {
            return None
        }
    };
    Some(record(
        format!("homebrew-uninstall-{started_at_ms}-{}", result.name),
        OperationCategory::HomebrewUninstall,
        OperationDetails::HomebrewUninstall(HomebrewUninstallOperationDetails {
            name: result.name.clone(),
            kind: result.kind,
            outcome: result.outcome,
            exit_code: result.exit_code,
        }),
        removed,
        result.released_bytes,
        started_at_ms,
        finished_at_ms,
    ))
}

pub(super) fn python_record(
    result: &PythonEnvironmentDeleteResult,
    started_at_ms: u64,
    finished_at_ms: u64,
) -> Option<OperationRecord> {
    let removed = match result.outcome {
        PythonEnvironmentDeleteOutcome::Removed => true,
        PythonEnvironmentDeleteOutcome::Failed => false,
        PythonEnvironmentDeleteOutcome::NotFound
        | PythonEnvironmentDeleteOutcome::NotAnEnvironment
        | PythonEnvironmentDeleteOutcome::OutsideScope
        | PythonEnvironmentDeleteOutcome::UnexpectedContents => return None,
    };
    Some(record(
        format!("python-environment-delete-{started_at_ms}"),
        OperationCategory::PythonEnvironmentDelete,
        OperationDetails::PythonEnvironmentDelete(PythonEnvironmentDeleteOperationDetails {
            path: result.path.clone(),
            outcome: result.outcome,
            removed_file_count: result.removed_file_count,
        }),
        removed,
        result.released_bytes,
        started_at_ms,
        finished_at_ms,
    ))
}

/// A failed attempt can still free bytes (a partly deleted environment), so the released
/// total is recorded either way and the failure only sets the warning outcome.
fn record(
    operation_id: String,
    category: OperationCategory,
    details: OperationDetails,
    removed: bool,
    released_bytes: u64,
    started_at_ms: u64,
    finished_at_ms: u64,
) -> OperationRecord {
    OperationRecord {
        schema_version: OPERATION_RECORD_SCHEMA_VERSION,
        operation_id,
        category,
        started_at_ms,
        finished_at_ms,
        outcome: if removed {
            OperationOutcome::Completed
        } else {
            OperationOutcome::CompletedWithWarnings
        },
        dry_run: false,
        selected_item_count: 1,
        affected_item_count: u64::from(removed),
        expected_bytes: released_bytes,
        released_bytes: Some(released_bytes),
        released_bytes_is_estimate: false,
        failed_item_count: u64::from(!removed),
        details,
    }
}

pub(super) fn append(record: Option<OperationRecord>) {
    let Some(record) = record else { return };
    let operation_id = record.operation_id.clone();
    if let Err(error) = HistoryService::append(record) {
        log::warn!(
            "developer_environment_history_save_failed operation_id={} outcome=not_saved error={}",
            mangodisk_platform::diagnostics::text(&operation_id),
            mangodisk_platform::diagnostics::text(&error)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::developer_environments::HomebrewPackageKind;

    fn homebrew(outcome: HomebrewUninstallOutcome, released: u64) -> HomebrewUninstallResult {
        HomebrewUninstallResult {
            schema_version: 1,
            name: "wget".to_string(),
            kind: HomebrewPackageKind::Formula,
            outcome,
            released_bytes: released,
            required_by: Vec::new(),
            exit_code: None,
        }
    }

    fn python(
        outcome: PythonEnvironmentDeleteOutcome,
        released: u64,
    ) -> PythonEnvironmentDeleteResult {
        PythonEnvironmentDeleteResult {
            schema_version: 1,
            path: "/Users/test/project/.venv".to_string(),
            outcome,
            released_bytes: released,
            removed_file_count: 7,
        }
    }

    #[test]
    fn removed_package_is_a_completed_record() {
        let record = homebrew_record(&homebrew(HomebrewUninstallOutcome::Removed, 42), 10, 20)
            .expect("a removal must be recorded");
        assert_eq!(record.category, OperationCategory::HomebrewUninstall);
        assert_eq!(record.outcome, OperationOutcome::Completed);
        assert_eq!(
            (
                record.affected_item_count,
                record.failed_item_count,
                record.released_bytes
            ),
            (1, 0, Some(42))
        );
    }

    #[test]
    fn failed_attempts_are_recorded_with_warnings() {
        for outcome in [
            HomebrewUninstallOutcome::Failed,
            HomebrewUninstallOutcome::StillInstalled,
        ] {
            let record = homebrew_record(&homebrew(outcome, 0), 10, 20).unwrap();
            assert_eq!(record.outcome, OperationOutcome::CompletedWithWarnings);
            assert_eq!(
                (record.affected_item_count, record.failed_item_count),
                (0, 1)
            );
        }
        let partial =
            python_record(&python(PythonEnvironmentDeleteOutcome::Failed, 5), 10, 20).unwrap();
        assert_eq!(partial.outcome, OperationOutcome::CompletedWithWarnings);
        assert_eq!(partial.released_bytes, Some(5));
    }

    #[test]
    fn rejected_requests_leave_no_record() {
        assert!(
            homebrew_record(&homebrew(HomebrewUninstallOutcome::NotInstalled, 0), 1, 2).is_none()
        );
        assert!(
            homebrew_record(&homebrew(HomebrewUninstallOutcome::StillRequired, 0), 1, 2).is_none()
        );
        for outcome in [
            PythonEnvironmentDeleteOutcome::NotFound,
            PythonEnvironmentDeleteOutcome::NotAnEnvironment,
            PythonEnvironmentDeleteOutcome::OutsideScope,
            PythonEnvironmentDeleteOutcome::UnexpectedContents,
        ] {
            assert!(python_record(&python(outcome, 0), 1, 2).is_none());
        }
    }

    #[test]
    fn python_record_keeps_identity_and_counts() {
        let record =
            python_record(&python(PythonEnvironmentDeleteOutcome::Removed, 9), 1, 2).unwrap();
        let OperationDetails::PythonEnvironmentDelete(details) = &record.details else {
            panic!("unexpected details");
        };
        assert_eq!(details.path, "/Users/test/project/.venv");
        assert_eq!(details.removed_file_count, 7);
    }
}
