//! `fugue.accounts.v1.AccountService` and the `quota` and `login` topics: the port of
//! `internal/app/{accounts_service,login_service,login_code,vendor_check}.go` for the vendors this
//! host has an adapter for, today Claude.
//!
//! Checks and logins are of the one account a vendor's CLI is signed in to (ADR 0013); the extra
//! accounts of the host configuration are registered by the vendor runtime. No call takes or
//! returns a vendor credential. A request is never formatted: `SubmitLoginCodeRequest.code` has no
//! `debug_redact` in the contract.

mod check;
mod login;
mod quota;
#[cfg(test)]
#[path = "../../tests/accounts_state.rs"]
mod tests;
mod view;

pub(crate) use check::Checked;

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::sync::Arc;
use std::time::Duration;

use fugue_claude::{ClaudeAdapter, ClaudeConfig};
use fugue_login::{Caller, LoginService};
use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_process::{Event as ProcessEvent, ProcessHost};
use fugue_proto::generated::fugue::accounts::v1 as pb;
use fugue_proto::generated::fugue::vendors::v1::Vendor;
use fugue_rpc::{CallContext, RpcResult, RpcRouter};
use fugue_transcript::Redactor;
use fugue_vendor_contract::{AccountVendor, Accounts, Adapter};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::Core;
use crate::config::LogLevel;
use crate::errors::rpc_error;
use crate::events::EventHub;
use crate::log::HostLogger;
use crate::state::{ClientKind, HostState};

const SERVICE: &str = "fugue.accounts.v1.AccountService";
const CLAUDE: &str = "claude";

/// What the host gives the vendor accounts.
pub(crate) struct Ports {
    /// Told what to kill when the host exits without closing.
    pub(crate) state: Arc<HostState>,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) logger: Arc<HostLogger>,
    /// The redactor of the adapter's sessions.
    pub(crate) redactor: Arc<dyn Redactor>,
    /// The host's environment. The adapter passes a child only the allowlisted variables.
    pub(crate) env: Vec<(OsString, OsString)>,
}

/// The vendor accounts of this host: what is known of each, the checks that learn it and the
/// logins that change it.
pub(crate) struct VendorAccounts {
    registry: Arc<Accounts>,
    checks: Arc<check::Checks>,
    logins: Arc<LoginService>,
    processes: ProcessHost,
    stop: CancellationToken,
    tasks: TaskTracker,
}

fn variable<'a>(env: &'a [(OsString, OsString)], name: &str) -> &'a OsStr {
    env.iter().find(|(key, _)| key == name).map_or(OsStr::new(""), |(_, value)| value)
}

fn process_host(env: &[(OsString, OsString)], logger: &Arc<HostLogger>) -> ProcessHost {
    let logger = Arc::clone(logger);
    ProcessHost::new(variable(env, "PATH").to_owned(), move |event| match event {
        ProcessEvent::Exited { session_id, pid, exit_code, .. } if !session_id.is_empty() => {
            let code = exit_code.unwrap_or(-1);
            logger.log(LogLevel::Info, &format!("vendor process exited session_id={session_id} pid={pid} exit_code={code}"));
        }
        ProcessEvent::Spawned { .. } | ProcessEvent::Exited { .. } => {}
        other => logger.log(LogLevel::Warn, &format!("vendor process: {other:?}")),
    })
}

/// Registers the two topics. Nothing is run until a call asks for it.
pub(crate) fn open(ports: Ports) -> Result<Arc<VendorAccounts>, Error> {
    let Ports { state, hub, logger, redactor, env } = ports;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let processes = process_host(&env, &logger);
    let (running, warned) = (processes.clone(), Arc::clone(&logger));
    state.on_forced_exit(move || {
        if !running.kill_now() {
            warned.log(LogLevel::Warn, "not all of what vendors left running was killed");
        }
    });
    let mut config = ClaudeConfig::new(processes.clone(), redactor, Arc::clone(&ids));
    config.xdg_runtime_dir = variable(&env, "XDG_RUNTIME_DIR").to_string_lossy().into_owned();
    config.host_env = env;
    let claude = ClaudeAdapter::new(config);

    let registry = Arc::new(Accounts::new(Arc::clone(&clock), &[AccountVendor { name: CLAUDE.to_owned(), direct_quota: true }]));
    let (stop, tasks) = (CancellationToken::new(), TaskTracker::new());
    quota::open(&hub, &registry, &logger, clock, &tasks, stop.clone())?;
    let adapters: HashMap<String, Arc<dyn Adapter>> = HashMap::from([(CLAUDE.to_owned(), Arc::new(claude.clone()) as Arc<dyn Adapter>)]);
    let checks = check::Checks::new(adapters, Arc::clone(&registry), Arc::clone(&logger), tasks.clone(), stop.clone());
    let login = Arc::new(login::ClaudeLogin::new(claude, Arc::clone(&checks)));
    let logins = login::open(&hub, &logger, login, ids)?;
    Ok(Arc::new(VendorAccounts { registry, checks, logins, processes, stop, tasks }))
}

impl VendorAccounts {
    /// What is known of the accounts. A session reports its quota and failures here.
    pub(crate) fn registry(&self) -> &Arc<Accounts> {
        &self.registry
    }

    /// The processes of this host: sessions start theirs here too, so that one kill before a
    /// forced exit reaches all of them.
    pub(crate) fn processes(&self) -> &ProcessHost {
        &self.processes
    }

    /// Stops every login and check and kills their processes, waiting until they are gone.
    pub(crate) async fn close(&self, deadline: Duration) -> Result<(), Error> {
        self.stop.cancel();
        self.tasks.close();
        let late = |what: &'static str| Error::new(Code::DeadlineExceeded, what);
        let logins = tokio::time::timeout(deadline, self.logins.close()).await.map_err(|_| late("the logins did not stop in time"));
        let tasks = tokio::time::timeout(deadline, self.tasks.wait()).await.map_err(|_| late("the account tasks did not stop in time"));
        // Last: it waits for the stops made for dropped handles. It signals nothing else, so the
        // two above must have stopped their own.
        let processes = self.processes.shutdown(deadline).await;
        logins.and(tasks).and(processes)
    }

    fn list(&self) -> Vec<pb::Account> {
        self.registry.snapshot().iter().map(view::wire).collect()
    }

    /// The check of one vendor this host has an adapter for: the kept one while it counts,
    /// unless `refresh` asks to run the CLI again.
    pub(crate) async fn probe(&self, vendor: &str, refresh: bool) -> Checked {
        match self.checks.kept(vendor).filter(|_| !refresh) {
            Some(checked) => checked,
            None => self.checks.shared(vendor).await,
        }
    }

    async fn check(&self, vendors: &[String]) -> Result<pb::CheckAccountsResponse, Error> {
        let mut names: Vec<String> = vendors.to_vec();
        if names.is_empty() {
            names = self.registry.snapshot().into_iter().map(|account| account.vendor).collect();
        }
        if names.iter().any(|name| self.registry.account(name, "").is_none()) {
            return Err(Error::new(Code::InvalidArgument, "unknown vendor for an account check"));
        }
        let checked = futures::future::join_all(names.iter().map(|name| self.checks.shared(name))).await;
        let checks = names
            .iter()
            .zip(checked)
            .map(|(name, checked)| pb::AccountCheck {
                vendor: vendor_of(name).into(),
                outcome: checked.outcome.as_str().to_owned(),
                ..Default::default()
            })
            .collect();
        Ok(pb::CheckAccountsResponse { checks, accounts: self.list(), ..Default::default() })
    }
}

fn name_of(vendor: Option<Vendor>) -> &'static str {
    match vendor {
        Some(Vendor::VENDOR_CLAUDE) => CLAUDE,
        Some(Vendor::VENDOR_CODEX) => "codex",
        Some(Vendor::VENDOR_AGY) => "agy",
        _ => "",
    }
}

fn vendor_of(name: &str) -> Vendor {
    match name {
        CLAUDE => Vendor::VENDOR_CLAUDE,
        "codex" => Vendor::VENDOR_CODEX,
        "agy" => Vendor::VENDOR_AGY,
        _ => Vendor::VENDOR_UNSPECIFIED,
    }
}

/// The principal of a leased connection. Every one is a client of this machine.
fn principal(core: &Core, ctx: &CallContext) -> RpcResult<&'static str> {
    let conn_id = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    Ok(match core.state.require_leased(conn_id)? {
        ClientKind::Tui => "tui",
        ClientKind::Cli => "cli",
        ClientKind::App => "app",
        ClientKind::AppBackground => "app_background",
    })
}

fn local(principal: &str) -> Caller<'_> {
    Caller { principal, local: true }
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>) -> RpcRouter {
    let (c_list, c_check, c_start) = (Arc::clone(core), Arc::clone(core), Arc::clone(core));
    let (c_cancel, c_submit) = (Arc::clone(core), Arc::clone(core));
    router
        .route_unary(SERVICE, "ListAccounts", move |ctx, _req: pb::ListAccountsRequest| {
            let core = Arc::clone(&c_list);
            async move {
                principal(&core, &ctx)?;
                Ok(pb::ListAccountsResponse { accounts: core.accounts.list(), ..Default::default() })
            }
        })
        .route_unary(SERVICE, "CheckAccounts", move |ctx, req: pb::CheckAccountsRequest| {
            let core = Arc::clone(&c_check);
            async move {
                principal(&core, &ctx)?;
                let names: Vec<String> = req.vendors.iter().map(|v| name_of(v.as_known()).to_owned()).collect();
                core.accounts.check(&names).await.map_err(|e| rpc_error(&e))
            }
        })
        .route_unary(SERVICE, "StartLogin", move |ctx, req: pb::StartLoginRequest| {
            let core = Arc::clone(&c_start);
            async move {
                let principal = principal(&core, &ctx)?;
                let vendor = name_of(req.vendor.as_known());
                let login_id = core.accounts.logins.start(local(principal), vendor).await.map_err(|e| rpc_error(&e))?;
                Ok(pb::StartLoginResponse { login_id, ..Default::default() })
            }
        })
        .route_unary(SERVICE, "CancelLogin", move |ctx, req: pb::CancelLoginRequest| {
            let core = Arc::clone(&c_cancel);
            async move {
                let principal = principal(&core, &ctx)?;
                let vendor = name_of(req.vendor.as_known());
                core.accounts.logins.cancel(local(principal), vendor).await.map_err(|e| rpc_error(&e))?;
                Ok(pb::CancelLoginResponse::default())
            }
        })
        .route_unary(SERVICE, "SubmitLoginCode", move |ctx, req: pb::SubmitLoginCodeRequest| {
            let core = Arc::clone(&c_submit);
            async move {
                // Wrapped first, so that it is wiped whatever refuses the call.
                let code = Secret::new(req.code);
                let principal = principal(&core, &ctx)?;
                let submitted = core.accounts.logins.submit_code(local(principal), &req.command_id, &req.login_id, code).await;
                submitted.map_err(|e| rpc_error(&e))?;
                Ok(pb::SubmitLoginCodeResponse::default())
            }
        })
}
