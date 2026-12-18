#[cfg(test)]
mod tests {
    use super::super::super::{CommonOptions, process_passed};
    use crate::process::ProcessStatus;
    use std::process::Command;
    use std::time::Duration;

    fn native_child(mode: &str, marker: &std::path::Path) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "validation::build_system::cancellation::tests::native_marker_child",
                "--nocapture",
            ])
            .env("COMPILER_LAB_BUILDER_CHILD", mode)
            .env("COMPILER_LAB_BUILDER_MARKER", marker);
        command
    }

    #[test]
    fn native_marker_child() {
        let Some(mode) = std::env::var_os("COMPILER_LAB_BUILDER_CHILD") else {
            return;
        };
        let marker =
            std::path::PathBuf::from(std::env::var_os("COMPILER_LAB_BUILDER_MARKER").unwrap());
        if mode == "descendant" {
            assert!(
                native_child("owned", &marker)
                    .spawn()
                    .unwrap()
                    .wait()
                    .unwrap()
                    .success()
            );
        } else {
            std::thread::sleep(Duration::from_millis(if mode == "other" {
                500
            } else {
                300
            }));
            std::fs::write(marker, "completed").unwrap();
        }
    }

    #[test]
    #[cfg(unix)]
    fn timeout_stops_owned_children_and_preserves_other_work() {
        let temporary = tempfile::tempdir().unwrap();
        let owned_marker = temporary.path().join("owned-marker");
        let other_marker = temporary.path().join("other-marker");
        let mut other = native_child("other", &other_marker).spawn().unwrap();
        let mut session = CommonOptions {
            out: temporary.path().join("evidence"),
            toolchain: "1.99.0".into(),
            timeout_ms: 50,
            max_storage_mib: 16,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let result = session
            .run(
                "owned-builder-timeout",
                &mut native_child("descendant", &owned_marker),
            )
            .unwrap();
        assert_eq!(result.status, ProcessStatus::Timeout);
        assert!(!process_passed(&result));
        assert!(other.wait().unwrap().success());
        assert!(other_marker.is_file());
        assert!(!owned_marker.exists());
    }
}
