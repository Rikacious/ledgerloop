-- Week 3: exception workflow and daily reporting (DOCUMENTATION §7.5).
--
-- Status lives outside the per-run `exceptions` table, keyed by the stable exception_key
-- (decision 20): every run is a fresh snapshot with new exception rows, but "resolved" must
-- carry over to the next run for the same problem without being copied forward. No row
-- means `open`.

CREATE TABLE exception_states (
    exception_key  TEXT        PRIMARY KEY,
    status         TEXT        NOT NULL DEFAULT 'open'
                               CHECK (status IN ('open', 'in_review', 'resolved', 'ignored')),
    assignee       TEXT,
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Append-only history: who changed what, from which status to which, with a note.
CREATE TABLE exception_events (
    id             BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    exception_key  TEXT        NOT NULL REFERENCES exception_states (exception_key),
    from_status    TEXT        NOT NULL,
    to_status      TEXT        NOT NULL,
    assignee       TEXT,
    note           TEXT,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX exception_events_key_idx ON exception_events (exception_key, id);

-- The IST day an exception belongs to, set by the matcher; null for runs made before this
-- migration. Used by GET /reports/daily.
ALTER TABLE exceptions ADD COLUMN business_date DATE;
