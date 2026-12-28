//! The RPCs and the single-item reads: the page, one item, its opened detail and a remote image
//! a message shows. The port of `internal/app/transcript_read.go`, `transcript_detail.go`,
//! `transcript_remote_image.go` and their handlers.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::transcript::v1::{
    ReadMessageAttachmentRequest, ReadRemoteImageRequest, ReadRemoteImageResponse, TranscriptItemDetailRequest,
    TranscriptItemDetailResponse, TranscriptItemRequest, TranscriptItemResponse, TranscriptPageRequest, TranscriptPageResponse,
    TranscriptRowsRequest, TranscriptSubagentRowsRequest, TranscriptSubagentsRequest,
};
use fugue_remoteimage::Image;
use fugue_rpc::{CallContext, RpcResult, RpcRouter};
use fugue_transcript::{annotate_text, build_detail, Content, Detail, DetailSource, ImageAnnotation, Kind, Redactor};
use fugue_vendorstore::{refusal_of, Reading, Refusal, StoredItem};

use super::cache::Verdict;
use super::content::{self, View};
use super::encode::encode;
use super::{item_error, locked_meanwhile, session_error, wire, wire_detail, wire_rows, Transcripts};
use crate::config::LogLevel;
use crate::errors::{logged, rpc_error};
use crate::log::HostLogger;
use crate::services::Core;
use crate::state::{ClientKind, HostState};

const SERVICE: &str = "fugue.transcript.v1.TranscriptService";
/// What a unary read may take.
const UNARY_LIMIT: Duration = Duration::from_secs(5);
/// The scan of the stored transcript and a fetch of ten seconds.
const IMAGE_LIMIT: Duration = Duration::from_secs(20);

const DEFAULT_PAGE: usize = 200;
const PAGE_MAX: usize = 500;
const SRC_MAX: usize = 4096;
/// The newest items of a session searched for the message that shows an address.
const IMAGE_SCAN_PAGE: usize = 500;
const IMAGE_SCAN_ITEMS: usize = 2000;

fn not_openable() -> Error {
    Error::new(Code::TranscriptItemNotOpenable, "the transcript item has no detail to open")
}

/// How often a response of several items is built before a change of a protected value under each
/// build refuses it.
pub(super) const MASK_ATTEMPTS: usize = 3;

pub(super) fn values_changing() -> Error {
    Error::new(Code::Unavailable, "the protected values kept changing; read again")
}

/// A thought the vendor redacted: its payload is a signature, never text.
pub(super) fn hides_text(item: &StoredItem) -> bool {
    Kind::parse(&item.kind) == Kind::Reasoning && item.metadata.reasoning_state == "redacted"
}

impl Transcripts {
    /// The stored content of an item, read and opened; `None` when it has none to show.
    pub(super) async fn opened(&self, session: &str, item: &StoredItem) -> Result<Option<Content>, Error> {
        if item.payload_id.is_empty() || hides_text(item) {
            return Ok(None);
        }
        let data = self.store.open_payload(session, &item.payload_id).await?;
        content::decode(Kind::parse(&item.kind), data.reveal())
    }

    /// The redacted view of one stored item.
    pub(super) async fn stored_view(&self, session: &str, item: &StoredItem) -> Result<View, Error> {
        let kind = Kind::parse(&item.kind);
        let content = self.opened(session, item).await?;
        Ok(content.map(|content| content::item_view(content, kind, self.mask.as_ref())).unwrap_or_default())
    }

    /// The views of `items`, or `None` while the vault is locked, locked meanwhile or is unknown:
    /// then nothing decrypted leaves.
    async fn views_of(&self, session: &str, items: &[StoredItem]) -> Result<Option<Vec<View>>, Error> {
        let Some(epoch) = self.read_epoch().await? else { return Ok(None) };
        let mut generation = self.mask.generation();
        for _ in 0..MASK_ATTEMPTS {
            let views = match self.views_for(session, items).await {
                Ok(views) => views,
                Err(err) if locked_meanwhile(&err) => return Ok(None),
                Err(err) => return Err(err),
            };
            if self.masked_alike(&mut generation) {
                return Ok(self.still(&epoch).then_some(views));
            }
        }
        Err(values_changing())
    }

    /// Whether no protected value changed since `generation`, so that the views built since were
    /// all masked with the values of now. `generation` moves on for the next attempt.
    pub(super) fn masked_alike(&self, generation: &mut u64) -> bool {
        std::mem::replace(generation, self.mask.generation()) == *generation
    }

    pub(super) async fn page(&self, session: &str, before: i64, limit: usize) -> Result<TranscriptPageResponse, Error> {
        if before < 0 {
            return Err(Error::new(Code::InvalidArgument, "transcript page cursor and limit must not be negative"));
        }
        let limit = if limit == 0 { DEFAULT_PAGE } else { limit.min(PAGE_MAX) };
        // One more than asked tells whether older items remain.
        let id = session.to_owned();
        let read = move |reads: &Reading<'_>| reads.snapshot(&id).and_then(|_| reads.transcript(&id, before, limit + 1));
        let mut items = self.store.reading(read).await.map_err(session_error)?;
        let has_more = items.len() > limit;
        if has_more {
            items.remove(0);
        }
        // The store gives the page oldest first; the read model is newest first.
        items.reverse();
        let views = self.views_of(session, &items).await?;
        let locked = views.is_none();
        let mut views = views.unwrap_or_default().into_iter();
        let entries = items.iter().map(|item| wire::entry(item, views.next(), locked)).collect::<Result<_, _>>()?;
        Ok(TranscriptPageResponse { entries, has_more, ..Default::default() })
    }

    pub(in crate::services) async fn item(&self, session: &str, id: &str) -> Result<TranscriptItemResponse, Error> {
        self.store.snapshot(session).await.map_err(session_error)?;
        let stored = self.store.stored_item(session, id).await.map_err(item_error)?;
        let mut read = None;
        if let Some(epoch) = self.read_epoch().await? {
            match self.opened(session, &stored).await {
                Ok(content) => {
                    let detail = content.map(|content| {
                        // The view is built from the unmasked content, which it masks field by
                        // field before shortening; the detail content is masked on its own.
                        let view = content::item_view(content.clone(), Kind::parse(&stored.kind), self.mask.as_ref());
                        let mut content = content;
                        content::redact(&mut content, self.mask.as_ref());
                        // The ids of the payloads that hold an attachment are the host's own.
                        if let Content::UserMessage(message) = &mut content {
                            message.files.iter_mut().for_each(|file| file.pieces.clear());
                        }
                        (view, encode(&content).into_bytes())
                    });
                    if self.still(&epoch) {
                        read = Some(detail);
                    }
                }
                Err(err) if locked_meanwhile(&err) => {}
                Err(err) => return Err(err),
            }
        }
        let locked = read.is_none();
        let (view, content) = read.flatten().map_or((None, Vec::new()), |(view, content)| (Some(view), content));
        Ok(wire::detail_item(wire::entry(&stored, view, locked)?, content))
    }

    /// What the row of one item shows when it opens.
    pub(super) async fn item_detail(&self, session: &str, id: &str, full: bool) -> Result<TranscriptItemDetailResponse, Error> {
        let row = self.store.snapshot(session).await.map_err(session_error)?;
        let stored = self.store.stored_item(session, id).await.map_err(item_error)?;
        let revision = u64::try_from(stored.revision).map_err(|_| Error::new(Code::Internal, "negative vendor item revision"))?;
        let answer = |detail| wire_detail::response(stored.id.clone(), revision, detail, self.mask.as_ref());
        let locked = || Ok(answer(Detail::locked()));
        let Some(epoch) = self.read_epoch().await? else { return locked() };
        let content = match self.opened(session, &stored).await {
            Ok(Some(content)) => content,
            Ok(None) => return Err(not_openable()),
            Err(err) if locked_meanwhile(&err) => return locked(),
            Err(err) => return Err(err),
        };
        // The row's view is built from the unmasked content; the detail text is the same
        // redaction without the shortening.
        let view = content::item_view(content.clone(), Kind::parse(&stored.kind), self.mask.as_ref());
        let item = wire_rows::row_item(&stored, Some(view), false)?;
        let mut masked = content;
        content::redact(&mut masked, self.mask.as_ref());
        let (text, input) = content::detail_fields(masked);
        let redactor: &dyn Redactor = self.mask.as_ref();
        let source = DetailSource {
            item: &item,
            vendor: &row.vendor,
            text: text.as_bytes(),
            input: input.as_bytes(),
            full,
            now: Some(self.clock.now()),
            redactor: Some(redactor),
            budget: 0,
        };
        // The wire form masks once more, so the vault is looked at after it.
        let response = build_detail(&source).map(answer);
        if !self.still(&epoch) {
            return locked();
        }
        response.ok_or_else(not_openable)
    }

    /// Whether one of the newest messages of the session shows `src` as a remote, allowed image.
    async fn shows_image(&self, session: &str, src: &str) -> Result<bool, Error> {
        let mut before = 0;
        for _ in 0..IMAGE_SCAN_ITEMS / IMAGE_SCAN_PAGE {
            let items = self.store.transcript(session, before, IMAGE_SCAN_PAGE).await.map_err(session_error)?;
            let Some(oldest) = items.first() else { return Ok(false) };
            before = oldest.sequence;
            for item in items.iter().rev() {
                let kind = Kind::parse(&item.kind);
                if !matches!(kind, Kind::UserMessage | Kind::AssistantMessage) {
                    continue;
                }
                let view = self.stored_view(session, item).await?;
                // A user's message is plain text: no image is read in it, so none is served for it.
                let annotations = annotate_text(&view.text, kind == Kind::UserMessage);
                let shown = |found: &ImageAnnotation| found.src == src && found.kind == "remote" && found.allowed;
                if annotations.is_some_and(|found| found.images.iter().any(shown)) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(super) async fn remote_image(&self, session: &str, src: &str) -> Result<Arc<Image>, Error> {
        if session.is_empty() || src.is_empty() || src.len() > SRC_MAX {
            return Err(Error::new(Code::InvalidArgument, "a session and an image address are required"));
        }
        self.store.snapshot(session).await.map_err(session_error)?;
        let locked = || Error::new(Code::VendorVaultLocked, "the vault is locked; the transcript cannot be read");
        let not_shown = || Error::new(Code::ImageRemoteNotInSession, "the address is not a remote image of this session");
        let epoch = self.read_epoch().await?.ok_or_else(locked)?;
        let class = fugue_urlpolicy::classify_image_src(src);
        if src != src.trim() || class.kind != fugue_urlpolicy::Kind::Remote || !class.allowed {
            return Err(not_shown());
        }
        // The address must be shown by the stored transcript, never only by the client's word.
        match self.verdicts.lookup(session, src, self.clock.now()) {
            Verdict::Shown => {}
            Verdict::Denied => return Err(not_shown()),
            Verdict::Unknown => {
                let shown = self.shows_image(session, src).await.map_err(|err| if locked_meanwhile(&err) { locked() } else { err })?;
                if !shown {
                    self.verdicts.record_denied(session, src, self.clock.now());
                    return Err(not_shown());
                }
                self.verdicts.record_shown(session, src);
            }
        }
        // Looked at again before the address leaves the host, and before the bytes go out.
        if !self.still(&epoch) {
            return Err(locked());
        }
        let image = self.images.fetch(session, src).await?;
        if !self.still(&epoch) {
            return Err(locked());
        }
        Ok(image)
    }
}

/// A vault that locked inside a store call is told apart from an unavailable store.
fn public(err: Error) -> Error {
    match refusal_of(&err) {
        Some(Refusal::VaultLocked) => Error::new(Code::VendorVaultLocked, "the vault is locked; the transcript cannot be read"),
        _ => err,
    }
}

/// The bytes of what a message was sent with go to the app that draws them, and to no other client.
fn app_only(state: &HostState, ctx: &CallContext) -> RpcResult<()> {
    let conn_id = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    match state.require_leased(conn_id)? {
        ClientKind::App => Ok(()),
        _ => Err(rpc_error(&Error::new(Code::PermissionDenied, "only the app client may read an attachment"))),
    }
}

/// Runs a read of a leased client and logs a refusal by its code and session, never its content.
async fn answered<T>(
    state: Arc<HostState>,
    ctx: CallContext,
    limit: Duration,
    (logger, operation, session): (Arc<HostLogger>, &'static str, String),
    work: impl Future<Output = Result<T, Error>>,
) -> RpcResult<T> {
    let conn_id = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    state.require_leased(conn_id)?;
    let timed_out = |_| Error::new(Code::Unavailable, "the transcript read took too long");
    tokio::time::timeout(limit, work).await.map_err(timed_out).and_then(|done| done).map_err(|err| {
        let err = public(err);
        logger.log(LogLevel::Warn, &format!("transcript rpc refused operation={operation} error_code={}{session}", err.code()));
        rpc_error(&err)
    })
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>, service: &Arc<Transcripts>) -> RpcRouter {
    macro_rules! unary {
        ($router:expr, $name:literal, $operation:literal, $limit:expr, $request:ty, |$service:ident, $req:ident| $work:expr) => {{
            let (state, shared) = (Arc::clone(&core.state), Arc::clone(service));
            $router.route_unary(SERVICE, $name, move |ctx, $req: $request| {
                let (state, $service) = (Arc::clone(&state), Arc::clone(&shared));
                let refusal = (Arc::clone(&$service.logger), $operation, logged("session_id", &$req.session_id));
                async move { answered(state, ctx, $limit, refusal, async move { $work }).await }
            })
        }};
    }
    let router = unary!(router, "TranscriptPage", "transcript_page", UNARY_LIMIT, TranscriptPageRequest, |s, req| {
        let limit = usize::try_from(req.limit).unwrap_or(PAGE_MAX);
        s.page(&req.session_id, req.before_sequence, limit).await
    });
    let router = unary!(router, "TranscriptItem", "transcript_item", UNARY_LIMIT, TranscriptItemRequest, |s, req| s
        .item(&req.session_id, &req.item_id)
        .await);
    let router = unary!(router, "TranscriptRows", "transcript_rows", UNARY_LIMIT, TranscriptRowsRequest, |s, req| s.rows(&req).await);
    let router = unary!(router, "TranscriptSubagents", "transcript_subagents", UNARY_LIMIT, TranscriptSubagentsRequest, |s, req| {
        s.subagents(&req.session_id, req.background_fallback_count.max(0)).await
    });
    let router =
        unary!(router, "TranscriptSubagentRows", "transcript_subagent_rows", UNARY_LIMIT, TranscriptSubagentRowsRequest, |s, req| s
            .subagent_rows(&req)
            .await);
    let router = unary!(router, "TranscriptItemDetail", "transcript_item_detail", UNARY_LIMIT, TranscriptItemDetailRequest, |s, req| {
        s.item_detail(&req.session_id, &req.item_id, req.full).await
    });
    let (state, shared) = (Arc::clone(&core.state), Arc::clone(service));
    let router = router.route_unary(SERVICE, "ReadMessageAttachment", move |ctx, req: ReadMessageAttachmentRequest| {
        let (state, s) = (Arc::clone(&state), Arc::clone(&shared));
        async move {
            app_only(&state, &ctx)?;
            let refusal = (Arc::clone(&s.logger), "message_attachment", logged("session_id", &req.session_id));
            answered(state, ctx, IMAGE_LIMIT, refusal, async move { s.message_attachment(&req.session_id, &req.item_id, req.index).await })
                .await
        }
    });
    unary!(router, "ReadRemoteImage", "remote_image", IMAGE_LIMIT, ReadRemoteImageRequest, |s, req| {
        let image = s.remote_image(&req.session_id, &req.src).await?;
        Ok(ReadRemoteImageResponse {
            data: image.data.clone(),
            media_type: image.media.as_str().to_owned(),
            width: i32::try_from(image.width).unwrap_or(i32::MAX),
            height: i32::try_from(image.height).unwrap_or(i32::MAX),
            ..Default::default()
        })
    })
}
