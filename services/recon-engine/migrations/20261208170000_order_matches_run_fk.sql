-- Decision 23, second part. With the FKs to orders and settlement lines gone, the FK to
-- recon_runs was still a per-row trigger: 27.0 s of the 30.7 s it took to insert the
-- 995,151 order matches of a 1M-order run (3.2 s without it; EXPLAIN ANALYZE, J-006).
-- The run row is inserted when the run starts, before any result is written, so the
-- reference holds by construction. Nothing deletes runs; a future cleanup must delete
-- this table's rows itself (there is no cascade any more).
-- Kept on batch_bank_matches and exceptions: hundreds to thousands of rows per run.
ALTER TABLE order_settlement_matches DROP CONSTRAINT order_settlement_matches_run_id_fkey;
