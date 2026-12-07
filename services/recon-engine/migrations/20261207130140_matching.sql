-- Week 2: reconciliation runs, matches and exceptions.
--
-- Run model: snapshot per run (DOCUMENTATION §14). A run recomputes everything from the
-- imported rows and writes its matches and exceptions under its own run_id, so runs are
-- reproducible and comparable. exception_key is stable across runs (kind + entity), which
-- lets a later run carry a status or note forward from an earlier one (week 3).
--
-- Conventions as in the ingestion migration: money in BIGINT paise, TEXT + CHECK instead
-- of enums, constraints named explicitly.

CREATE TABLE recon_runs (
    id                   BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    status               TEXT        NOT NULL DEFAULT 'running'
                                     CHECK (status IN ('running', 'succeeded', 'failed')),
    as_of                DATE        NOT NULL,  -- IST business day the run judges "overdue" against
    started_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at          TIMESTAMPTZ,
    elapsed_ms           BIGINT,
    error                TEXT,
    orders_matched       INTEGER     NOT NULL DEFAULT 0 CHECK (orders_matched >= 0),
    orders_unmatched     INTEGER     NOT NULL DEFAULT 0 CHECK (orders_unmatched >= 0),
    batches_matched      INTEGER     NOT NULL DEFAULT 0 CHECK (batches_matched >= 0),
    batches_unmatched    INTEGER     NOT NULL DEFAULT 0 CHECK (batches_unmatched >= 0),
    bank_rows_unmatched  INTEGER     NOT NULL DEFAULT 0 CHECK (bank_rows_unmatched >= 0),
    exceptions_total     INTEGER     NOT NULL DEFAULT 0 CHECK (exceptions_total >= 0),
    -- A run is finished exactly when it is no longer running; only failed runs carry an error.
    CONSTRAINT recon_runs_finished_when_done CHECK ((status = 'running') = (finished_at IS NULL)),
    CONSTRAINT recon_runs_error_only_when_failed CHECK ((status = 'failed') = (error IS NOT NULL))
);

-- Stage 1: an order and the gateway payment line that settled it.
CREATE TABLE order_settlement_matches (
    run_id              BIGINT NOT NULL REFERENCES recon_runs (id) ON DELETE CASCADE,
    order_id            BIGINT NOT NULL REFERENCES orders (id),
    settlement_line_id  BIGINT NOT NULL REFERENCES settlement_lines (id),
    method              TEXT   NOT NULL CHECK (method IN ('payment_id', 'order_ref')),
    -- Each side is used at most once per run.
    CONSTRAINT order_settlement_matches_run_order_key UNIQUE (run_id, order_id),
    CONSTRAINT order_settlement_matches_run_line_key UNIQUE (run_id, settlement_line_id)
);

-- Stage 2: a settlement batch (all lines sharing a settlement_id) and its bank movement.
CREATE TABLE batch_bank_matches (
    run_id               BIGINT NOT NULL REFERENCES recon_runs (id) ON DELETE CASCADE,
    settlement_id        TEXT   NOT NULL,
    bank_transaction_id  BIGINT NOT NULL REFERENCES bank_transactions (id),
    method               TEXT   NOT NULL CHECK (method IN ('utr', 'amount_window', 'amount_tolerance')),
    batch_net_paise      BIGINT NOT NULL,  -- signed: negative for a refund-only batch
    bank_amount_paise    BIGINT NOT NULL,  -- signed: credit - debit
    CONSTRAINT batch_bank_matches_run_settlement_key UNIQUE (run_id, settlement_id),
    CONSTRAINT batch_bank_matches_run_bank_row_key UNIQUE (run_id, bank_transaction_id)
);

CREATE TABLE exceptions (
    id                   BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    run_id               BIGINT NOT NULL REFERENCES recon_runs (id) ON DELETE CASCADE,
    kind                 TEXT   NOT NULL CHECK (kind IN (
                             'missing_settlement', 'partial_payment', 'excess_fee',
                             'delayed_settlement', 'duplicate_refund', 'batch_mismatch',
                             'orphan_bank_credit', 'unknown_settlement_line', 'missing_payout')),
    severity             TEXT   NOT NULL CHECK (severity IN ('low', 'medium', 'high')),
    delta_paise          BIGINT NOT NULL CHECK (delta_paise >= 0),  -- ₹ at stake; direction is in detail
    exception_key        TEXT   NOT NULL,  -- stable across runs, e.g. 'excess_fee:pay_…'
    -- Business references (text ids as they appear in the files), whichever apply to the kind.
    order_ref            TEXT,
    payment_id           TEXT,
    txn_id               TEXT,
    settlement_id        TEXT,
    bank_transaction_id  BIGINT REFERENCES bank_transactions (id),
    bank_ref             TEXT,
    bank_date            DATE,
    detail               TEXT   NOT NULL,
    CONSTRAINT exceptions_run_key UNIQUE (run_id, exception_key)
);
-- GET /recon-runs/{id}/exceptions pages by id within a run (keyset pagination).
CREATE INDEX exceptions_run_id_id_idx ON exceptions (run_id, id);
