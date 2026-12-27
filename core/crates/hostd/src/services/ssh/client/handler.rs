//! The callbacks of one connection: the host key check, and the refusal of every channel a server
//! opens. The library accepts them by default.

use std::sync::{Arc, Mutex, PoisonError};

use russh::client::{ChannelOpenHandle, Handler, Msg, Session};
use russh::keys::PublicKeyOrCertificate;
use russh::Channel;
use tokio_util::sync::DropGuard;

use super::hostkey::HostCheck;
use super::report::{Failure, Hop, Report, Status, Step};

/// What the handshake got to.
#[derive(Default)]
pub(super) struct Verdict {
    /// The server showed its key, so a later failure is one of authentication.
    pub(super) reached: bool,
    pub(super) refused: Option<Failure>,
}

pub(super) struct Callbacks {
    pub(super) check: Arc<HostCheck>,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) hop: Hop,
    pub(super) report: Arc<Report>,
    pub(super) verdict: Arc<Mutex<Verdict>>,
    /// Dropped with the handler, when the connection has ended.
    pub(super) _ended: DropGuard,
}

impl Handler for Callbacks {
    type Error = russh::Error;

    async fn check_server_key(&mut self, presented: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        self.verdict.lock().unwrap_or_else(PoisonError::into_inner).reached = true;
        self.report.step(Step::Handshake, self.hop, Status::Ok);
        self.report.step(Step::HostKey, self.hop, Status::Running);
        // No certificate was asked for.
        let PublicKeyOrCertificate::PublicKey { key, .. } = presented else { return Ok(false) };
        match self.check.verify(&self.host, self.port, key) {
            Ok(Some(warning)) => self.report.warn(warning),
            Ok(None) => {}
            Err(failure) => {
                let failure = self.report.fail(failure);
                self.verdict.lock().unwrap_or_else(PoisonError::into_inner).refused = Some(failure);
                return Ok(false);
            }
        }
        self.report.step(Step::HostKey, self.hop, Status::Ok);
        self.report.step(Step::Auth, self.hop, Status::Running);
        Ok(true)
    }

    // A channel and its reply that are dropped are refused.

    async fn server_channel_open_session(&mut self, _: Channel<Msg>, _: ChannelOpenHandle, _: &mut Session) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_direct_tcpip(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: u32,
        _: &str,
        _: u32,
        _: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: u32,
        _: &str,
        _: u32,
        _: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_direct_streamlocal(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_forwarded_streamlocal(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        _: Channel<Msg>,
        _: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: u32,
        _: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}
