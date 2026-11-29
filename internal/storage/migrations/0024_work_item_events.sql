-- FUG-117: metadata-only change journal behind the durable `workitems` topic.
-- Never stores sealed content (title, snapshot, steps, or note).

CREATE TABLE work_item_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    at INTEGER NOT NULL
);
