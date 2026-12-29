//! What the served host refuses or grants by its own bounds.

use fugue_proto::generated::fugue::host::v1 as hostpb;

use crate::support::Home;

const HOST: &str = "/fugue.host.v1.HostService/";

#[test]
fn a_hello_over_the_limit_or_of_another_version_is_refused() {
    let home = Home::new();
    let host = home.serve();
    let body = format!(r#"{{"clientName":"{}","supportedApiVersions":["v1"]}}"#, "a".repeat(70_000));
    let (_, answer) = host.connect().post(&format!("{HOST}Hello"), "application/json", body.as_bytes());
    let answer = String::from_utf8_lossy(&answer);
    assert!(answer.contains("resource_exhausted") && answer.contains("65541"), "{answer}");
    let (status, answer) =
        host.connect().post(&format!("{HOST}Hello"), "application/json", br#"{"clientName":"old","supportedApiVersions":["v0"]}"#);
    assert_ne!(status, 200, "{}", String::from_utf8_lossy(&answer));
    host.stop();
}

#[test]
fn the_heavy_slots_follow_the_configuration_of_the_host() {
    let home = Home::new();
    home.config("[host]\nheavy_commands = 2\n");
    let host = home.serve();
    let acquire = format!("{HOST}AcquireHeavySlot");
    let mut streams: Vec<_> = (0..3).map(|_| host.cli().stream(&acquire, &hostpb::AcquireHeavySlotRequest::default())).collect();
    let mut third = streams.pop().unwrap();
    for slot in &mut streams {
        assert!(slot.message::<hostpb::AcquireHeavySlotResponse>().acquired);
    }
    assert!(!third.has_answered(), "a third slot was granted");
    drop(streams);
    assert!(third.message::<hostpb::AcquireHeavySlotResponse>().acquired);
    host.stop();
}
