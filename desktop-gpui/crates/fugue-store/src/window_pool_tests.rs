use super::*;

#[test]
fn the_pool_has_eight_distinct_ids_and_slot_zero_is_the_main_window() {
    assert_eq!(MAX_WINDOWS, 8);
    assert_eq!(WINDOW_IDS[0], MAIN_WINDOW_ID);
    for (n, id) in WINDOW_IDS.iter().enumerate() {
        assert_eq!(pool_index(id), Some(n));
        assert!(uuid::Uuid::parse_str(id).is_ok(), "{id} is not a UUID");
    }
}

#[test]
fn a_new_window_takes_the_lowest_id_that_is_not_open() {
    assert_eq!(lowest_free(&[]), Some(WINDOW_IDS[0]));
    assert_eq!(lowest_free(&[WINDOW_IDS[0]]), Some(WINDOW_IDS[1]));
    assert_eq!(lowest_free(&[WINDOW_IDS[0], WINDOW_IDS[2]]), Some(WINDOW_IDS[1]), "a closed slot is reused before a higher one");
    assert_eq!(lowest_free(&[WINDOW_IDS[1]]), Some(WINDOW_IDS[0]), "the main window's id returns when it is closed");
}

#[test]
fn with_every_id_open_there_is_none_left() {
    let all: Vec<&str> = WINDOW_IDS.to_vec();
    assert_eq!(lowest_free(&all), None);
    assert_eq!(lowest_free(&all[..7]), Some(WINDOW_IDS[7]));
}

#[test]
fn an_id_outside_the_pool_is_unknown_and_holds_no_slot() {
    assert_eq!(pool_index("00000000-0000-4000-8000-000000000000"), None);
    assert!(is_main(MAIN_WINDOW_ID));
    assert!(!is_main(WINDOW_IDS[1]));
    assert_eq!(lowest_free(&["00000000-0000-4000-8000-000000000000"]), Some(WINDOW_IDS[0]));
}
