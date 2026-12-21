package transcript

// The words of a verb on a row: its label, and its running form while it works.

func verbLabel(verb string, running bool) string {
	if running {
		if label := runningLabel(verb); label != "" {
			return label
		}
	}
	if label := fileVerbLabel(verb); label != "" {
		return label
	}
	if label := otherVerbLabel(verb); label != "" {
		return label
	}
	return "Called"
}

// fileVerbLabel and otherVerbLabel are switches rather than maps, so a label costs no allocation.
func fileVerbLabel(verb string) string {
	switch verb {
	case VerbRead:
		return "Read"
	case VerbEdited:
		return "Edited"
	case VerbCreated:
		return "Created"
	case VerbDeleted:
		return "Deleted"
	case VerbSearched:
		return "Searched"
	case VerbListed:
		return "Listed"
	case VerbRan:
		return "Ran"
	}
	return ""
}

func otherVerbLabel(verb string) string {
	switch verb {
	case VerbFetched:
		return "Fetched"
	case VerbWeb:
		return "Searched the web"
	case VerbSubagent:
		return "Ran subagent"
	case VerbPlan:
		return "Updated plan"
	case VerbApproval:
		return "Waiting for approval"
	case VerbQuestion:
		return "Asked you"
	case VerbHook:
		return "Hook"
	}
	return ""
}

// runningLabel is the label of the verbs that have a running form; the others read the same either way.
func runningLabel(verb string) string {
	switch verb {
	case VerbRead:
		return "Reading"
	case VerbSearched:
		return "Searching"
	case VerbListed:
		return "Listing"
	case VerbRan:
		return textRunning
	case VerbFetched:
		return "Fetching"
	case VerbWeb:
		return "Searching the web"
	case VerbSubagent:
		return "Running subagent"
	}
	return ""
}

// The wording a client used to write itself (FUG-410): the host words every pill and note of a row.
const (
	labelCompacting    = "Compacting context\u2026"
	labelCompactFailed = "Compaction did not finish"
	labelLocked        = "locked"
	labelOpen          = "Open"
	labelPartial       = "partial"
	labelOverlapped    = "overlapped"
	noteFilesShort     = "The list is shorter than the count: the snapshot left files out."
	noteCut            = "Only the first part of this message is shown."
	labelShowMore      = "Show more"
	labelCopyMarkdown  = "Copy markdown"
	labelCopied        = "Copied"
	noteLocked         = "Locked. Unlock the vault to read this message."
	noteLoading        = "Loading\u2026"
)

// failedLabel is the pill of a group with failed calls; empty when none failed.
func failedLabel(failed int64) string {
	if failed <= 0 {
		return ""
	}
	return itoa(failed) + " failed"
}
