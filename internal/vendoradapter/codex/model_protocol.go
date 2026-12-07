package codex

// The model/list wire shapes (FUG-125, FUG-222).

type (
	// ModelListParams is the request payload for model/list.
	ModelListParams struct {
		Cursor *string `json:"cursor,omitempty"`
		Limit  *int    `json:"limit,omitempty"`
	}
	// ModelEntry is one model entry in model/list.
	ModelEntry struct {
		ID          string `json:"id"`
		Model       string `json:"model"`
		DisplayName string `json:"displayName"`
		Description string `json:"description"`
		Hidden      bool   `json:"hidden"`
		IsDefault   bool   `json:"isDefault"`
		// SupportedReasoningEfforts is nil when an older CLI omits it, which
		// reads as "unknown", not "no effort".
		SupportedReasoningEfforts []ReasoningEffortOption `json:"supportedReasoningEfforts"`
	}
	// ReasoningEffortOption is one effort a model offers; only the id is read.
	ReasoningEffortOption struct {
		ReasoningEffort string `json:"reasoningEffort"`
	}
	// ModelListResponse is the response payload for model/list.
	ModelListResponse struct {
		Data       []ModelEntry `json:"data"`
		NextCursor *string      `json:"nextCursor"`
	}
)
