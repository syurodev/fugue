//! What the host answers on a connection, read in whole messages: one read of a socket may end
//! anywhere, and what it leaves behind would be taken for the start of the next answer.

use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncReadExt as _, ReadBuf};

use super::DEADLINE;

/// One byte at a time, so that nothing past what is asked for is taken off the connection.
async fn byte(reader: &mut (impl AsyncRead + Unpin)) -> u8 {
    let mut byte = [0];
    let read = tokio::time::timeout(DEADLINE, reader.read_exact(&mut byte)).await;
    assert!(matches!(read, Ok(Ok(_))), "the answer stopped in the middle");
    byte[0]
}

async fn exactly(reader: &mut (impl AsyncRead + Unpin), length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    let read = tokio::time::timeout(DEADLINE, reader.read_exact(&mut bytes)).await;
    assert!(matches!(read, Ok(Ok(_))), "the answer stopped in the middle");
    bytes
}

/// The status line and the headers, with the empty line that ends them, as they came.
pub(super) async fn head(reader: &mut (impl AsyncRead + Unpin)) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(byte(reader).await);
    }
    String::from_utf8(head).unwrap()
}

/// The next chunk of a body sent in chunks; empty is the last one.
async fn chunk(reader: &mut (impl AsyncRead + Unpin)) -> Vec<u8> {
    let mut size = Vec::new();
    while !size.ends_with(b"\r\n") {
        size.push(byte(reader).await);
    }
    let size = usize::from_str_radix(std::str::from_utf8(&size).unwrap().trim_end(), 16).unwrap();
    let chunk = exactly(reader, size).await;
    assert_eq!(exactly(reader, 2).await, b"\r\n");
    chunk
}

fn length_of(head: &str) -> Option<usize> {
    let head = head.to_ascii_lowercase();
    let length = head.split("\r\ncontent-length:").nth(1)?;
    Some(length.split("\r\n").next()?.trim().parse().unwrap())
}

/// One whole answer: its head, then all of its body.
pub(super) async fn answer(reader: &mut (impl AsyncRead + Unpin)) -> String {
    let head = head(reader).await;
    let body = match length_of(&head) {
        Some(length) => exactly(reader, length).await,
        None => {
            assert!(head.to_ascii_lowercase().contains("\r\ntransfer-encoding: chunked"), "an answer of no known length: {head}");
            let mut body = Vec::new();
            loop {
                let next = chunk(reader).await;
                if next.is_empty() {
                    break body;
                }
                body.extend(next);
            }
        }
    };
    head + &String::from_utf8_lossy(&body)
}

/// The first whole message of a stream, or the whole answer that refused to open one.
pub(super) async fn first_message(reader: &mut (impl AsyncRead + Unpin)) -> String {
    let head = head(reader).await;
    if let Some(length) = length_of(&head) {
        return head + &String::from_utf8_lossy(&exactly(reader, length).await);
    }
    message(reader).await
}

/// The next message of a stream whose head is read: a flag byte, the length of the message and
/// the message, however the chunks cut it. Bytes past it in its last chunk are lost.
pub(super) async fn message(reader: &mut (impl AsyncRead + Unpin)) -> String {
    let mut body: Vec<u8> = Vec::new();
    loop {
        if let [_, a, b, c, d, rest @ ..] = body.as_slice() {
            let length = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
            if let Some(message) = rest.get(..length) {
                return String::from_utf8_lossy(message).into_owned();
            }
        }
        let next = chunk(reader).await;
        assert!(!next.is_empty(), "the stream ended in the middle of a message");
        body.extend(next);
    }
}

/// Hands out one byte at each read, as a slow connection may.
struct Trickle(std::collections::VecDeque<u8>);

impl AsyncRead for Trickle {
    fn poll_read(mut self: Pin<&mut Self>, _: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        if let Some(next) = self.0.pop_front() {
            buf.put_slice(&[next]);
        }
        Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn an_answer_that_arrives_byte_by_byte_is_read_whole_and_no_further() {
    let plain = "HTTP/1.1 200 OK\r\nContent-Length: 17\r\n\r\n{\"hostVersion\":1}";
    let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
    let mut both = Trickle(format!("{plain}{chunked}").into_bytes().into());
    assert!(answer(&mut both).await.ends_with("\r\n\r\n{\"hostVersion\":1}"));
    assert!(answer(&mut both).await.ends_with("\r\n\r\nabcde"));
    assert!(both.0.is_empty());

    // The envelope of a message of 11 bytes, cut in its length and in its text.
    let message = r#"{"code":"x"}"#;
    let mut stream = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n\x02\0\0\r\n".to_vec();
    stream.extend(format!("7\r\n\0\x0c{}\r\n", &message[..5]).into_bytes());
    stream.extend(format!("7\r\n{}\r\nrest", &message[5..]).into_bytes());
    let mut stream = Trickle(stream.into());
    assert_eq!(first_message(&mut stream).await, message);
    assert_eq!(stream.0.len(), 4);
}
