use fugue_store::DbWarningCode;

use super::*;

#[test]
fn a_cut_schema_list_says_how_to_add_what_is_missing() {
    assert!(schema_warning(DbWarningCode::Truncated).contains("by name or pattern below"));
    assert_eq!(schema_warning(DbWarningCode::NotVisible), fugue_store::database_warning_text(DbWarningCode::NotVisible));
}

#[test]
fn only_a_label_of_ones_own_is_custom() {
    assert!(is_custom_label("perf-lab"));
    assert!(!is_custom_label("") && !is_custom_label("prod"));
}
