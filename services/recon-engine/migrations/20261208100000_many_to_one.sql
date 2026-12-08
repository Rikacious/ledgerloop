-- Week 3, Stage 4 (DOCUMENTATION §7.3): one bank credit with no UTR can pay several
-- settlement batches at once (a "sweep"). Such a credit appears in batch_bank_matches once
-- per batch it pays, with method day_total or subset_sum.

ALTER TABLE batch_bank_matches DROP CONSTRAINT batch_bank_matches_method_check;
ALTER TABLE batch_bank_matches ADD CONSTRAINT batch_bank_matches_method_check
    CHECK (method IN ('utr', 'amount_window', 'amount_tolerance', 'day_total', 'subset_sum'));

-- A bank row still pays at most one batch per run through the one-to-one methods; only the
-- many-to-one methods may repeat it. (The matcher also never mixes the two for one row: a
-- row is used by exactly one pass.)
ALTER TABLE batch_bank_matches DROP CONSTRAINT batch_bank_matches_run_bank_row_key;
CREATE UNIQUE INDEX batch_bank_matches_run_bank_row_single_key
    ON batch_bank_matches (run_id, bank_transaction_id)
    WHERE method IN ('utr', 'amount_window', 'amount_tolerance');

-- Stage 4 rows the matcher declined to guess: more candidate batches than the subset search
-- allows, or more than one subset adding up to the credit.
ALTER TABLE recon_runs
    ADD COLUMN subset_cap_exceeded INTEGER NOT NULL DEFAULT 0 CHECK (subset_cap_exceeded >= 0),
    ADD COLUMN subset_ambiguous    INTEGER NOT NULL DEFAULT 0 CHECK (subset_ambiguous >= 0);
