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
    let (mut reader, writer) = UnixStream::pair().unwrap();
    assert_eq!(write_without_waiting(&writer, b"first\n", PIPE_BUF), 6);
    let mut read = [0; 6];
    reader.read_exact(&mut read).unwrap();
    assert_eq!(&read, b"first\n");

    writer.set_nonblocking(true).unwrap();
    fill(&writer);
    writer.set_nonblocking(false).unwrap();
    // Returns at once: a write would wait for the reader for good.
    assert_eq!(write_without_waiting(&writer, b"lost\n", PIPE_BUF), 0);
}

/// Writes to a socket that is non-blocking until it takes no more.
fn fill(mut socket: &UnixStream) {
    while socket.write(&[0; 4096]).is_ok() {}
    while socket.write(&[0]).is_ok() {}
}

/// Takes `room` writes, and has no room after the last of them.
struct Narrow {
    socket: UnixStream,
    room: usize,
    taken: Vec<Vec<u8>>,
}

impl Write for &mut Narrow {
    fn write(&mut self, part: &[u8]) -> io::Result<usize> {
        self.taken.push(part.to_vec());
        if self.taken.len() == self.room {
            fill(&self.socket);
        }
        Ok(part.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl AsFd for &mut Narrow {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.socket.as_fd()
    }
}

#[test]
fn a_long_line_goes_in_pieces_and_loses_its_rest_when_the_room_ends() {
    let narrow = |room| {
        let (socket, peer) = UnixStream::pair().unwrap();
        socket.set_nonblocking(true).unwrap();
        (Narrow { socket, room, taken: Vec::new() }, peer)
    };
    let long = format!("{}\n", "x".repeat(1199));

    let (mut roomy, _peer) = narrow(usize::MAX);
    let mut cut = false;
    write_line(&mut roomy, long.clone(), 512, &mut cut);
    assert_eq!(roomy.taken.iter().map(Vec::len).collect::<Vec<_>>(), [512, 512, 176]);
    assert_eq!((roomy.taken.concat(), cut), (long.clone().into_bytes(), false));

    let (mut full, _peer) = narrow(1);
    write_line(&mut full, long, 512, &mut cut);
    assert_eq!((full.taken.len(), cut), (1, true));
    // Nothing gets out: the cut line still has no end.
    write_line(&mut full, "lost\n".to_owned(), 512, &mut cut);
    assert_eq!((full.taken.len(), cut), (1, true));

    let (mut next, _peer) = narrow(usize::MAX);
    write_line(&mut next, "next\n".to_owned(), 512, &mut cut);
    assert_eq!((next.taken.concat(), cut), (b"\nnext\n".to_vec(), false));
}
