-- invoice-extractor's own tables, in schema `extractor` of the shared Postgres (decision 30).
-- recon-engine never reads these: approved invoices reach it through the outbox and its API.

-- One row per LLM call, committed as soon as the call returns, before the invoice row is
-- written: a paid answer is never lost to a later failure, and it is the extraction cache,
-- keyed (sha256, model, prompt_version).
CREATE TABLE extractor.extractions (
    id                  BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    sha256              TEXT COLLATE "C" NOT NULL,
    model               TEXT NOT NULL,
    prompt_version      TEXT NOT NULL,
    served_model        TEXT NOT NULL DEFAULT '',
    stop_reason         TEXT NOT NULL,
    output              JSONB,              -- the InvoiceExtraction; NULL when there was none
    hops                JSONB NOT NULL,     -- [{model, input_tokens, output_tokens, ...}]
    input_tokens        INTEGER NOT NULL,   -- summed over hops, cache tokens included
    output_tokens       INTEGER NOT NULL,
    cost_micro_usd      BIGINT,             -- NULL: a model with no price in the table
    latency_ms          INTEGER NOT NULL,       -- 0 on a cache hit
    cache_hit           BOOLEAN NOT NULL,       -- answered from an earlier row: cost 0
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX extractions_cache_key ON extractor.extractions (sha256, model, prompt_version)
    WHERE output IS NOT NULL;

CREATE TABLE extractor.invoices (
    id                  BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    sha256              TEXT COLLATE "C" NOT NULL UNIQUE,  -- the same file is one invoice
    file_name           TEXT NOT NULL,
    media_type          TEXT NOT NULL
        CHECK (media_type IN ('application/pdf', 'image/jpeg', 'image/png')),
    size_bytes          INTEGER NOT NULL CHECK (size_bytes BETWEEN 1 AND 10485760),
    content             BYTEA NOT NULL,
    status              TEXT NOT NULL
        CHECK (status IN ('needs_review', 'extracted', 'approved', 'rejected')),
    extraction_id       BIGINT REFERENCES extractor.extractions (id),
    -- The fields as extracted, then as corrected by reviewers (InvoiceExtraction JSON).
    fields              JSONB,
    corrected_fields    TEXT[] NOT NULL DEFAULT '{}',
    rule_results        JSONB NOT NULL DEFAULT '[]',  -- the last validation, for display
    -- Parsed key, filled when the fields parse. Duplicate bills: see the index below.
    supplier_gstin      TEXT COLLATE "C",
    financial_year      TEXT COLLATE "C",
    invoice_no_norm     TEXT COLLATE "C",
    invoice_date        DATE,
    grand_total_paise   BIGINT,
    duplicate_of        BIGINT REFERENCES extractor.invoices (id),
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (status <> 'approved' OR (duplicate_of IS NULL AND grand_total_paise IS NOT NULL))
);

-- A supplier may not reuse an invoice number within a financial year (CGST Rules 46(b)).
-- One live invoice per bill: the first upload owns the key; a later one is stored with
-- duplicate_of set (excluded here) and goes to review. A rejected invoice releases the key.
CREATE UNIQUE INDEX invoices_bill_key
    ON extractor.invoices (supplier_gstin, financial_year, invoice_no_norm)
    WHERE duplicate_of IS NULL AND status <> 'rejected' AND supplier_gstin IS NOT NULL;

-- The review queue, keyset-paged by id.
CREATE INDEX invoices_status_id ON extractor.invoices (status, id);

-- Why an invoice needs review: replaced whenever the invoice is re-validated.
CREATE TABLE extractor.review_reasons (
    invoice_id          BIGINT NOT NULL REFERENCES extractor.invoices (id) ON DELETE CASCADE,
    code                TEXT NOT NULL,
    field               TEXT NOT NULL DEFAULT '',
    detail              TEXT NOT NULL DEFAULT ''
);
CREATE INDEX review_reasons_invoice ON extractor.review_reasons (invoice_id);

-- Append-only history: uploaded, corrected, approved, rejected, sent.
CREATE TABLE extractor.invoice_events (
    id                  BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    invoice_id          BIGINT NOT NULL REFERENCES extractor.invoices (id) ON DELETE CASCADE,
    event               TEXT NOT NULL,
    actor               TEXT NOT NULL DEFAULT '',
    detail              JSONB NOT NULL DEFAULT '{}',
    at                  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX invoice_events_invoice ON extractor.invoice_events (invoice_id, id);

-- Transactional outbox: written in the same transaction as the approval, sent to
-- recon-engine's POST /payables by the sender task. One payable per invoice.
CREATE TABLE extractor.outbox (
    id                  BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    invoice_id          BIGINT NOT NULL UNIQUE REFERENCES extractor.invoices (id),
    payload             JSONB NOT NULL,
    status              TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'sent', 'failed')),
    attempts            INTEGER NOT NULL DEFAULT 0,
    next_attempt_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error          TEXT NOT NULL DEFAULT '',
    response_status     INTEGER,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    sent_at             TIMESTAMPTZ
);
CREATE INDEX outbox_due ON extractor.outbox (next_attempt_at, id) WHERE status = 'pending';
