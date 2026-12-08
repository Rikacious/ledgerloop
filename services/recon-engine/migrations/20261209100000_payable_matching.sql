-- Week 5, Stage 5 (DOCUMENTATION §7.10): approved payables matched against bank debits,
-- inside the reconciliation run.

CREATE TABLE payable_matches (
    run_id               BIGINT NOT NULL REFERENCES recon_runs (id) ON DELETE CASCADE,
    payable_id           BIGINT NOT NULL REFERENCES payables (id),
    bank_transaction_id  BIGINT NOT NULL REFERENCES bank_transactions (id),
    method               TEXT   NOT NULL CHECK (method IN ('reference', 'amount', 'tds', 'combined')),
    paid_paise           BIGINT NOT NULL CHECK (paid_paise > 0),  -- the whole debit
    tds_rate_bp          INTEGER CHECK (tds_rate_bp IN (10, 100, 200, 1000)),
    CONSTRAINT payable_matches_run_payable_key UNIQUE (run_id, payable_id),
    -- Only the tds method, or a reference payment net of TDS, carries a rate.
    CONSTRAINT payable_matches_tds_rate_check
        CHECK (method IN ('tds', 'reference') OR tds_rate_bp IS NULL),
    CONSTRAINT payable_matches_tds_method_has_rate
        CHECK (method <> 'tds' OR tds_rate_bp IS NOT NULL)
);
-- A debit pays at most one payable per run, unless it is a combined payment.
CREATE UNIQUE INDEX payable_matches_run_bank_row_single_key
    ON payable_matches (run_id, bank_transaction_id)
    WHERE method <> 'combined';

ALTER TABLE exceptions DROP CONSTRAINT exceptions_kind_check;
ALTER TABLE exceptions ADD CONSTRAINT exceptions_kind_check CHECK (kind IN (
    'missing_settlement', 'partial_payment', 'excess_fee', 'delayed_settlement',
    'duplicate_refund', 'batch_mismatch', 'orphan_bank_credit', 'unknown_settlement_line',
    'missing_payout', 'overdue_payable', 'payment_mismatch', 'duplicate_payment',
    'unexplained_debit'));
ALTER TABLE exceptions ADD COLUMN payable_id BIGINT REFERENCES payables (id);

ALTER TABLE recon_runs
    ADD COLUMN payables_matched   INTEGER NOT NULL DEFAULT 0 CHECK (payables_matched >= 0),
    ADD COLUMN payables_unmatched INTEGER NOT NULL DEFAULT 0 CHECK (payables_unmatched >= 0);
