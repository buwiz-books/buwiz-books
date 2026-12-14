use app::business_rules::scans::ScanNote;
use serde_json::{Value, json};

fn sample() -> Value {
    json!({"row":{"description_normalized":"meralco power bill","reference_normalized":"bill-1234"},
        "matched":["a","b","c"],"effects":[{"action_family":"assign_category"},{"action_family":"add_tag"},{"action_family":"route_review"}],
        "conflicts":[]})
}

#[test]
fn model_cannot_change_scan_outcome_or_invent_evidence() {
    let snapshot = sample();
    for (outcome, evidence, valid) in [
        ("matched", "meralco", true),
        ("matched", "bill-1234", true),
        ("conflict", "meralco", false),
        ("matched", "", false),
        ("matched", "fiction", false),
    ] {
        let note: ScanNote =
            serde_json::from_value(json!({"outcome":outcome,"evidence":evidence,"highlight":"add_tag"})).unwrap();
        assert_eq!(note.checked(&snapshot).is_some(), valid);
    }
}

#[test]
fn only_actual_highlights_can_be_explained() {
    let mut snapshot = sample();
    for (outcome, highlight, valid) in [
        ("matched", "assign_party", false),
        ("conflict", "assign_category", false),
        ("conflict", "conflict", true),
        ("no_match", "no_match", true),
    ] {
        if outcome == "conflict" {
            snapshot["conflicts"] = json!([{}]);
        }
        if outcome == "no_match" {
            snapshot["conflicts"] = json!([]);
            snapshot["matched"] = json!([]);
        }
        let note: ScanNote =
            serde_json::from_value(json!({"outcome":outcome,"evidence":"meralco","highlight":highlight})).unwrap();
        assert_eq!(note.checked(&snapshot).is_some(), valid);
    }
}
