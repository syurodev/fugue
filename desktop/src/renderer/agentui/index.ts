// The agent-driven screens (agent-ui, FUG-303): the prefill adapter contract, the policy for when a draft may land in a
// form, and the fixed-frame parts every adopting module shows. Modules import from here; the data layer owns the
// receiver and the request store.

export { AgentBanner } from "./AgentBanner";
export { AgentDiff } from "./AgentDiff";
export { AgentMarker } from "./AgentMarker";
export { AgentReplaceCard } from "./AgentReplaceCard";
export { AgentSecretNote } from "./AgentSecretNote";
export {
  type AgentChange,
  type Applied,
  agentChanges,
  applyDraft,
  clearsStoredSecret,
  type PrefillAdapter,
  type PrefillField,
  stillAgentFilled,
} from "./adapter";
export { decidePrefill, type PrefillSituation, type PrefillTarget } from "./policy";
export {
  type AgentApplication,
  type AgentAsk,
  type AgentRequestParams,
  type AgentRequestState,
  useAgentRequests,
} from "./useAgentRequests";
