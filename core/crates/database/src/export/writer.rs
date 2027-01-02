//! Off-runtime blocking file writer for streaming exports.
//!
//! Creates `.fugue-export-<id>` relative to the open directory descriptor, writes chunks in a
//! bounded queue, flushes and fsyncs on finish, and places the file with `linkat` or `renameat`.
//! Dropping or aborting the writer closes the channel so the blocking task unlinks the temp file
//! immediately.

use std::io::Write;

use fugue_platform::errcode::{Code, Error};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::export::path::{open_temp_file, place_temp_file, ExportTarget};

const WRITER_QUEUE_CAP: usize = 4;

enum WriteCmd {
    Chunk(Vec<u8>),
    Finish,
}

/// Async handle to a blocking export writer task.
pub(crate) struct BlockingExportWriter {
    tx: Option<mpsc::Sender<WriteCmd>>,
    handle: JoinHandle<Result<(), Error>>,
}

impl BlockingExportWriter {
    /// Spawns the blocking writer and waits until the temporary file is opened.
    pub(crate) async fn start(
        target: ExportTarget,
        tmp_id: String,
        overwrite: bool,
        #[cfg(test)] fail_first_chunk: bool,
    ) -> Result<Self, Error> {
        let (tx, mut rx) = mpsc::channel::<WriteCmd>(WRITER_QUEUE_CAP);
        let (ready_tx, ready_rx) = oneshot::channel::<Result<(), Error>>();
        let handle = tokio::task::spawn_blocking(move || {
            let (mut file, mut guard) = match open_temp_file(&target, &tmp_id) {
                Ok(pair) => {
                    let _ = ready_tx.send(Ok(()));
                    pair
                }
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                    return Ok(());
                }
            };
            while let Some(cmd) = rx.blocking_recv() {
                match cmd {
                    WriteCmd::Chunk(bytes) => {
                        #[cfg(test)]
                        if fail_first_chunk {
                            drop(file);
                            let _ = guard.cleanup();
                            return Err(Error::new(Code::Internal, "write the export file"));
                        }
                        if let Err(err) = file.write_all(&bytes) {
                            drop(file);
                            let _ = guard.cleanup();
                            return Err(Error::wrap(Code::Internal, "write the export file", err));
                        }
                    }
                    WriteCmd::Finish => {
                        if let Err(err) = file.flush() {
                            drop(file);
                            let _ = guard.cleanup();
                            return Err(Error::wrap(Code::Internal, "flush the export file", err));
                        }
                        if let Err(err) = file.sync_all() {
                            drop(file);
                            let _ = guard.cleanup();
                            return Err(Error::wrap(Code::Internal, "sync the export file", err));
                        }
                        drop(file);
                        let placed = place_temp_file(&target, &mut guard, overwrite);
                        if placed.is_err() {
                            let _ = guard.cleanup();
                        }
                        return placed;
                    }
                }
            }
            drop(file);
            let _ = guard.cleanup();
            Err(Error::new(Code::Canceled, "the export was aborted"))
        });

        match ready_rx.await {
            Ok(Ok(())) => Ok(Self { tx: Some(tx), handle }),
            Ok(Err(err)) => {
                let _ = handle.await;
                Err(err)
            }
            Err(_) => {
                let _ = handle.await;
                Err(Error::new(Code::Internal, "create the export file"))
            }
        }
    }

    /// Queues a formatted chunk for writing on the blocking thread.
    pub(crate) async fn send_chunk(&self, bytes: Vec<u8>) -> Result<(), Error> {
        let Some(tx) = &self.tx else {
            return Err(Error::new(Code::Internal, "the export writer is closed"));
        };
        tx.send(WriteCmd::Chunk(bytes)).await.map_err(|_| Error::new(Code::Internal, "write the export file"))
    }

    /// Flushes, fsyncs, and places the temporary file at its destination.
    pub(crate) async fn finish(mut self) -> Result<(), Error> {
        let tx = self.tx.take();
        if let Some(tx) = tx {
            let _ = tx.send(WriteCmd::Finish).await;
            drop(tx);
        }
        self.handle.await.map_err(|_| Error::new(Code::Internal, "finish the export file"))?
    }

    /// Stops the writer and waits until the temporary file has been removed.
    pub(crate) async fn abort(mut self) {
        drop(self.tx.take());
        let _ = self.handle.await;
    }
}
