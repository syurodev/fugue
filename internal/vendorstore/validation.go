package vendorstore

import (
	"reflect"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// ItemMetadata field names that carry an enumerated or shared value.
const (
	metadataOrigin         = "Origin"
	metadataReasoningState = "ReasoningState"
	metadataStatus         = "Status"
	metadataChangeKind     = "ChangeKind"
	metadataDecider        = "Decider"
	metadataSource         = "Source"
	metadataLevel          = "Level"
	metadataTaskID         = "TaskID"
)

func validateItemMetadata(item *Item) error {
	fields := map[string][]string{
		KindUserMessage:      {metadataOrigin},
		KindAssistantMessage: {"Model", metadataTaskID},
		KindReasoning:        {metadataReasoningState, metadataTaskID},
		KindToolCall:         {"Tool", metadataStatus, "ExitCode", "DurationMillis", "WorkerID", metadataTaskID, "Resumes"},
		KindFileChange:       {metadataChangeKind, "LinesAdded", "LinesRemoved", metadataTaskID},
		KindApproval:         {"RequestKind", "Decision", metadataDecider, "Receipt"},
		KindPlan:             {"StepCount", "CurrentStep"},
		KindSubagent:         {metadataStatus, metadataTaskID, "Tool", "StepCount", "DurationMillis", "Background", "Model"},
		KindCommand:          {metadataSource},
		KindTeamProposal:     {"ProposalID", "AgentCount", "Decision"},
		KindTaskLink:         {metadataTaskID, "Agent", metadataStatus},
		KindUsage:            {"InputTokens", "OutputTokens", "CacheTokens", "Cost"},
		KindQuota:            {"Account", "Window", "Used", "ResetAt"},
		KindNotice:           {metadataLevel, "Code", "FindingCount", "FindingFiles", "ScanIncomplete"},
		KindTurnDiff:         {metadataStatus, "FilesAdded", "FilesModified", "FilesDeleted", "FilesRenamed", "LinesAdded", "LinesRemoved", "Overlapped"},
	}
	if _, ok := fields[item.Kind]; !ok {
		return errcode.New(errcode.InvalidArgument, "unknown transcript kind")
	}
	if err := validateMetadataEnums(item); err != nil {
		return err
	}
	if item.Metadata.OriginalContentBytes < 0 || item.Metadata.OriginalRawBytes < 0 {
		return errcode.New(errcode.InvalidArgument, "original bytes cannot be negative")
	}
	if item.Metadata.ContentTruncated != (item.Metadata.OriginalContentBytes > 0) {
		return errcode.New(errcode.InvalidArgument, "content truncation flag must match original content bytes")
	}
	if item.Metadata.RawTruncated != (item.Metadata.OriginalRawBytes > 0) {
		return errcode.New(errcode.InvalidArgument, "raw truncation flag must match original raw bytes")
	}
	value := reflect.ValueOf(item.Metadata)
	for i := range value.NumField() {
		name := value.Type().Field(i).Name
		if isCommonItemMetadataField(name) {
			continue
		}
		if !value.Field(i).IsZero() && !slices.Contains(fields[item.Kind], name) {
			return errcode.New(errcode.InvalidArgument, "metadata field does not belong to item kind")
		}
	}
	return nil
}

func isCommonItemMetadataField(name string) bool {
	switch name {
	case metadataOrigin, "ContentTruncated", "RawTruncated", "OriginalContentBytes", "OriginalRawBytes":
		return true
	default:
		return false
	}
}

func validateMetadataEnums(item *Item) error {
	metadata := item.Metadata
	enums := map[string][]string{
		metadataOrigin:         {"user", "lead", "fugue", "vendor"},
		metadataReasoningState: {"plain", "summary", "redacted"},
		metadataChangeKind:     {"add", "modify", "delete", "rename"},
		metadataDecider:        {"user", "policy", "lead"},
		metadataSource:         {"vendor", "fugue"},
		metadataLevel:          {"info", "warning", "error"},
	}
	values := map[string]string{
		metadataOrigin:         metadata.Origin,
		metadataReasoningState: metadata.ReasoningState,
		metadataChangeKind:     metadata.ChangeKind,
		metadataDecider:        metadata.Decider,
		metadataSource:         metadata.Source,
		metadataLevel:          metadata.Level,
	}
	for field, value := range values {
		if value != "" && !slices.Contains(enums[field], value) {
			return errcode.New(errcode.InvalidArgument, "invalid item metadata enum")
		}
	}
	if item.Kind == KindTurnDiff && metadata.Status != "" && !validTurnDiffStatus(metadata.Status) {
		return errcode.New(errcode.InvalidArgument, "invalid turn diff status")
	}
	if item.Kind == KindToolCall && metadata.Status != "" && !validToolStatus(metadata.Status) {
		return errcode.New(errcode.InvalidArgument, "invalid tool status")
	}
	return nil
}
