//! The configuration calls: what is in force, whether a file reads, and field patches.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::RpcResult;
use fugue_workspace::config::{validate_config, EnvTagRule, Patch, PatchValue, Tier};
use fugue_workspace::Kind;
use serde_json::Value;

use super::errors::{refused, said};
use super::lifecycle::{too_large, CONFIG_MAX_BYTES};
use super::work::{Begun, Lane};
use super::{effective, view, Caller, WorkspaceHost};
use crate::services::dedup::{fingerprint, Fingerprint};

const PATCHES_MAX: usize = 64;

/// One patch as the request spelled it.
struct Asked {
    key: String,
    delete: bool,
    value: Option<Value>,
}

fn asked(patches: &[pb::ConfigPatch]) -> RpcResult<Vec<Asked>> {
    patches
        .iter()
        .map(|patch| {
            let delete = match fugue_proto::patch_op(patch) {
                Some(pb::ConfigPatchOp::CONFIG_PATCH_OP_SET) => false,
                Some(pb::ConfigPatchOp::CONFIG_PATCH_OP_DELETE) => true,
                Some(pb::ConfigPatchOp::CONFIG_PATCH_OP_UNSPECIFIED) => {
                    return Err(said(Code::InvalidArgument, "config patch operation is required"))
                }
                None => return Err(said(Code::InvalidArgument, "unsupported config patch operation")),
            };
            let value = fugue_proto::patch_value(patch).map_err(|_| said(Code::InvalidArgument, "encode config patches"))?;
            Ok(Asked { key: patch.dotted_key.clone(), delete, value })
        })
        .collect()
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

/// A number with no fraction, as far as it fits.
fn integer(value: &Value) -> Option<i64> {
    let number = value.as_f64().filter(|n| n.fract() == 0.0)?;
    // The bounds are the nearest floats outside `i64`.
    (-9.223_372_036_854_775e18..9.223_372_036_854_775e18).contains(&number).then_some(number as i64)
}

fn env_tag(value: &Value) -> Option<EnvTagRule> {
    let rule = value.as_object().filter(|rule| rule.len() == 2)?;
    Some(EnvTagRule { pattern: text(rule.get("match")?)?, tag: text(rule.get("tag")?)? })
}

fn patch_value(value: &Value) -> PatchValue {
    match value {
        Value::String(text) => PatchValue::String(text.clone()),
        Value::Bool(flag) => PatchValue::Bool(*flag),
        Value::Number(_) => integer(value).map_or(PatchValue::Unusable, PatchValue::Int),
        Value::Array(items) => match items.iter().map(text).collect() {
            Some(strings) => PatchValue::Strings(strings),
            None => items.iter().map(env_tag).collect::<Option<_>>().map_or(PatchValue::Unusable, PatchValue::EnvTags),
        },
        Value::Null | Value::Object(_) => PatchValue::Unusable,
    }
}

/// A set without a value is a wrong value; a delete takes none.
fn patches(asked: Vec<Asked>) -> Vec<Patch> {
    asked
        .into_iter()
        .map(|patch| {
            let value = (!patch.delete).then(|| patch.value.as_ref().map_or(PatchValue::Unusable, patch_value));
            Patch { key: patch.key, value }
        })
        .collect()
}

fn patch_fingerprint(id: &str, expected_hash: &str, asked: &[Asked]) -> Fingerprint {
    let mut parts = vec![id.as_bytes().to_vec(), expected_hash.as_bytes().to_vec()];
    for patch in asked {
        parts.push(patch.key.as_bytes().to_vec());
        parts.push(vec![u8::from(patch.delete)]);
        // Empty for no value, which no JSON is.
        parts.push(patch.value.as_ref().map_or_else(Vec::new, |value| value.to_string().into_bytes()));
    }
    fingerprint(&parts.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

impl WorkspaceHost {
    pub(super) async fn effective(
        self: Arc<Self>,
        _: Caller,
        req: pb::GetEffectiveConfigRequest,
    ) -> RpcResult<pb::GetEffectiveConfigResponse> {
        self.on_workspace(req.id, move |host, db, id| {
            let workspace = host.model.get(db, id).map_err(refused)?;
            host.watch.note(&workspace);
            if workspace.pending_confirmation {
                host.publish("pending_confirmation", &workspace);
            }
            let provenance = workspace.config.provenance.iter().map(|(key, tier)| (key.clone(), *tier as i64)).collect();
            let mut response = pb::GetEffectiveConfigResponse { provenance, ..Default::default() };
            fugue_proto::set_effective_values(&mut response, effective::values(&workspace.config))
                .map_err(|_| said(Code::Internal, "encode effective workspace configuration"))?;
            Ok(response)
        })
        .await?
    }

    /// Reads a file without writing it. Every file that does not read gives one issue, also when
    /// no key or place is known; the Go host gives none then.
    pub(super) async fn validate(self: Arc<Self>, _: Caller, req: pb::ValidateConfigRequest) -> RpcResult<pb::ValidateConfigResponse> {
        if req.raw_toml.len() > CONFIG_MAX_BYTES {
            return Err(too_large());
        }
        let issues = self
            .work
            .run("", Lane::Files, self.wait, move || match validate_config(Tier::Workspace, &req.raw_toml) {
                Ok(()) => Ok(Vec::new()),
                Err(error) if error.kind == Kind::ConfigInvalid => {
                    let (line, column) = error.position.unwrap_or_default();
                    Ok(vec![pb::ConfigIssue {
                        key: error.key.unwrap_or_default(),
                        line: line.into(),
                        column: column.into(),
                        message: "invalid configuration".to_owned(),
                        ..Default::default()
                    }])
                }
                Err(error) => Err(refused(error)),
            })
            .await??;
        Ok(pb::ValidateConfigResponse { issues, ..Default::default() })
    }

    pub(super) async fn patch(
        self: Arc<Self>,
        caller: Caller,
        req: pb::PatchWorkspaceConfigRequest,
    ) -> RpcResult<pb::PatchWorkspaceConfigResponse> {
        let asked = asked(&req.patches)?;
        if req.command_id.is_empty() {
            return Err(said(Code::InvalidArgument, "command_id is required"));
        }
        if asked.is_empty() || asked.len() > PATCHES_MAX {
            return Err(said(Code::InvalidArgument, "config patch count must be between 1 and 64"));
        }
        let request = patch_fingerprint(&req.workspace_id, &req.expected_hash, &asked);
        let workspace: pb::Workspace = self
            .on_workspace(req.workspace_id, move |host, db, id| {
                let running = match host.patches.begin(&req.command_id, request).map_err(|error| crate::errors::rpc_error(&error))? {
                    // As the first attempt answered: what is there now belongs to later changes.
                    Begun::Done((changed, answered)) => return answered.map_or_else(|| host.answer(db, caller, &changed), Ok),
                    Begun::Run(running) => running,
                };
                let changed = match host.model.patch_config(db, id, &req.expected_hash, &patches(asked)) {
                    Ok(changed) => changed,
                    Err(error) => {
                        // A change that stands is done: a retry answers with it.
                        if let Some((stored, raw)) = host.stored_anyway(db, "config_changed") {
                            let answer = (raw.len() <= CONFIG_MAX_BYTES).then(|| view::workspace(&stored, raw));
                            running.done((stored, answer));
                        }
                        return Err(refused(error));
                    }
                };
                host.changed("config_changed", &changed);
                let answered = host.answer(db, caller, &changed);
                // A retry of an attempt that could not read it back answers with what was stored.
                let kept = db.take_stored().map(|(stored, raw)| view::workspace(&stored, raw));
                running.done((changed, answered.as_ref().ok().cloned().or(kept)));
                answered
            })
            .await??;
        Ok(pb::PatchWorkspaceConfigResponse { workspace: workspace.into(), ..Default::default() })
    }
}
