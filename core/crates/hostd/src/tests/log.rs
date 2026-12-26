use std::io::Read;
use std::os::unix::net::UnixStream;

use super::*;

#[test]
fn a_message_is_one_bounded_line() {
    let forged = line(LogLevel::Warn, "boot\nforged\rline");
    assert!(forged.ends_with("level=warn msg=boot forged line\n"), "{forged}");
    let long = line(LogLevel::Info, &"é".repeat(LINE_MAX));
    assert!(long.len() <= LINE_MAX && long.ends_with("é\n"), "{}", long.len());
}

#[test]
fn a_line_is_written_when_there_is_room_and_dropped_when_there_is_none() {
    let (mut reader, mut writer) = UnixStream::pair().unwrap();
    write_without_waiting(&writer, "first\n");
    let mut read = [0; 6];
    reader.read_exact(&mut read).unwrap();
    assert_eq!(&read, b"first\n");

    writer.set_nonblocking(true).unwrap();
    while writer.write(&[0; 4096]).is_ok() {}
    while writer.write(&[0]).is_ok() {}
    writer.set_nonblocking(false).unwrap();
    // Returns at once: a write would wait for the reader for good.
    write_without_waiting(&writer, "lost\n");
}
