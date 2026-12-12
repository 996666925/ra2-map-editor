use super::smoke::save_video_smoke_summary;
use serde_json::{Value, json};

#[test]
fn completed_independent_video_gate_updates_summary_and_preserves_other_evidence() {
    for (key, relative) in [
        (
            "native_video_long_smoke",
            "native-video-long/video-long-report.json",
        ),
        (
            "native_video_transport_smoke",
            "native-video-transport/video-transport-report.json",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path();
        let detail = output.join(relative);
        std::fs::create_dir_all(detail.parent().unwrap()).unwrap();
        std::fs::write(&detail, br#"{"passed":true}"#).unwrap();
        std::fs::write(
            output.join("report.json"),
            br#"{"passed":false,"status":"starting","retained":{"frames":3579}}"#,
        )
        .unwrap();
        save_video_smoke_summary(output, key, relative).unwrap();
        let report: Value =
            serde_json::from_slice(&std::fs::read(output.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["passed"], true);
        assert_eq!(report["status"], "completed");
        assert_eq!(report["retained"], json!({"frames":3579}));
        assert_eq!(report[key], json!({"passed":true,"report":relative}));
    }
}

#[test]
fn incomplete_or_invalid_video_evidence_never_promotes_summary() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path();
    let original = br#"{"passed":false,"status":"starting"}"#;
    let summary = output.join("report.json");
    std::fs::write(&summary, original).unwrap();
    for detail in [
        None,
        Some(r#"{"passed":false}"#),
        Some(r#"{"passed":"true"}"#),
        Some("invalid"),
    ] {
        if let Some(detail) = detail {
            std::fs::write(output.join("detail.json"), detail).unwrap();
        }
        assert!(save_video_smoke_summary(output, "video", "detail.json").is_err());
        assert_eq!(std::fs::read(&summary).unwrap(), original);
    }
    std::fs::write(output.join("detail.json"), br#"{"passed":true}"#).unwrap();
    std::fs::write(&summary, b"[]").unwrap();
    assert!(save_video_smoke_summary(output, "video", "detail.json").is_err());
    assert_eq!(std::fs::read(summary).unwrap(), b"[]");
}
