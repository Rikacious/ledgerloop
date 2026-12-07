-- Week 1: ingestion schema.
--
-- Conventions
--   * Money is BIGINT paise. Never floats.
--   * Instants are timestamptz (stored UTC). Business days are DATE in IST (Asia/Kolkata),
--     stored explicitly so SQL never has to convert time zones to group by day.
--   * Small closed sets use TEXT + CHECK rather than Postgres enums: adding a value later is
--     a one-line constraint change instead of ALTER TYPE.
--   * Blank references (UTR, bank ref_no) are stored as NULL, not ''.
--
-- Idempotency
--   * Same file again        -> UNIQUE (kind, file_sha256) on imports.
--   * Same row in a new file -> a UNIQUE natural key per table, used as the explicit
--                               ON CONFLICT target by the importer.

CREATE TABLE imports (
    id              BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind            TEXT        NOT NULL CHECK (kind IN ('orders', 'settlements', 'bank')),
    file_name       TEXT        NOT NULL,
    file_sha256     BYTEA       NOT NULL CHECK (octet_length(file_sha256) = 32),
    account_ref     TEXT,
    rows_total      INTEGER     NOT NULL DEFAULT 0 CHECK (rows_total >= 0),
    rows_inserted   INTEGER     NOT NULL DEFAULT 0 CHECK (rows_inserted >= 0),
    rows_duplicate  INTEGER     NOT NULL DEFAULT 0 CHECK (rows_duplicate >= 0),
    rows_rejected   INTEGER     NOT NULL DEFAULT 0 CHECK (rows_rejected >= 0),
    elapsed_ms      BIGINT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT imports_kind_file_sha256_key UNIQUE (kind, file_sha256),
    -- Bank statements belong to an account; other kinds don't.
    CONSTRAINT imports_account_ref_only_for_bank CHECK ((kind = 'bank') = (account_ref IS NOT NULL)),
    CONSTRAINT imports_counts_add_up CHECK (rows_inserted + rows_duplicate + rows_rejected = rows_total)
);

CREATE TABLE import_errors (
    id          BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    import_id   BIGINT  NOT NULL REFERENCES imports (id) ON DELETE CASCADE,
    line_no     INTEGER NOT NULL CHECK (line_no >= 1),
    raw_line    TEXT    NOT NULL,
    reason      TEXT    NOT NULL
);
-- GET /imports/{id} lists errors in line order.
CREATE INDEX import_errors_import_id_line_no_idx ON import_errors (import_id, line_no);

CREATE TABLE orders (
    id              BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    order_id        TEXT        NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL,
    business_date   DATE        NOT NULL,  -- IST calendar day of created_at
    customer_ref    TEXT        NOT NULL,
    amount_paise    BIGINT      NOT NULL CHECK (amount_paise > 0),
    payment_method  TEXT        NOT NULL CHECK (payment_method IN ('upi', 'card', 'netbanking', 'wallet')),
    payment_id      TEXT        NOT NULL,
    status          TEXT        NOT NULL CHECK (status IN ('paid', 'refunded', 'partially_refunded')),
    refunded_paise  BIGINT      NOT NULL,
    import_id       BIGINT      NOT NULL REFERENCES imports (id),
    CONSTRAINT orders_order_id_key UNIQUE (order_id),
    -- Named explicitly: a CHECK spanning two columns would otherwise be called "orders_check".
    CONSTRAINT orders_refund_within_amount CHECK (refunded_paise BETWEEN 0 AND amount_paise)
);

CREATE TABLE settlement_lines (
    id              BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    txn_id          TEXT        NOT NULL,
    txn_type        TEXT        NOT NULL CHECK (txn_type IN ('payment', 'refund')),
    payment_id      TEXT        NOT NULL,
    order_ref       TEXT        NOT NULL,
    settlement_id   TEXT        NOT NULL,
    settlement_utr  TEXT,
    settled_on      DATE        NOT NULL,  -- IST business day of the payout
    txn_at          TIMESTAMPTZ NOT NULL,
    method          TEXT        NOT NULL CHECK (method IN ('upi', 'card', 'netbanking', 'wallet')),
    gross_paise     BIGINT      NOT NULL,
    fee_paise       BIGINT      NOT NULL CHECK (fee_paise >= 0),
    gst_paise       BIGINT      NOT NULL CHECK (gst_paise >= 0),
    net_paise       BIGINT      NOT NULL,
    import_id       BIGINT      NOT NULL REFERENCES imports (id),
    CONSTRAINT settlement_lines_txn_id_key UNIQUE (txn_id),
    CONSTRAINT settlement_lines_net_arithmetic CHECK (net_paise = gross_paise - fee_paise - gst_paise),
    CONSTRAINT settlement_lines_sign_by_type CHECK (
        (txn_type = 'payment' AND gross_paise > 0) OR (txn_type = 'refund' AND gross_paise < 0)
    )
);

CREATE TABLE bank_transactions (
    id               BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    account_ref      TEXT   NOT NULL,
    -- SHA-256 over (account, value_date, narration, ref_no, debit, credit, balance).
    -- Bank rows have no id of their own; the running balance makes identical-looking
    -- payments distinct while the same row in an overlapping statement hashes the same.
    row_fingerprint  BYTEA  NOT NULL CHECK (octet_length(row_fingerprint) = 32),
    txn_date         DATE   NOT NULL,
    value_date       DATE   NOT NULL,
    narration        TEXT   NOT NULL,
    ref_no           TEXT,
    debit_paise      BIGINT NOT NULL DEFAULT 0 CHECK (debit_paise >= 0),
    credit_paise     BIGINT NOT NULL DEFAULT 0 CHECK (credit_paise >= 0),
    balance_paise    BIGINT NOT NULL,  -- may be negative (overdraft accounts)
    import_id        BIGINT NOT NULL REFERENCES imports (id),
    CONSTRAINT bank_transactions_account_fingerprint_key UNIQUE (account_ref, row_fingerprint),
    CONSTRAINT bank_transactions_one_side CHECK ((debit_paise > 0) <> (credit_paise > 0))
);
