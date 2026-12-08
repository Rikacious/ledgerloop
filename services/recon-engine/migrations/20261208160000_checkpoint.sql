-- Week 3 checkpoint (DOCUMENTATION §14, decisions 23 and 24; journal J-006 and J-009).

-- Decision 23: the per-order match rows no longer carry foreign keys to the input tables.
-- Each FK ran a trigger per inserted row; writing a 1M-order run spent 89 of its 96 s in
-- the result write. The matcher writes these rows in one transaction from ids it has just
-- read, and input rows are never deleted, so the references hold by construction.
-- Kept: the FK to recon_runs (one parent row; ON DELETE CASCADE removes a run's results)
-- and the FKs on batch_bank_matches and exceptions (hundreds to thousands of rows per run).
ALTER TABLE order_settlement_matches
    DROP CONSTRAINT order_settlement_matches_order_id_fkey,
    DROP CONSTRAINT order_settlement_matches_settlement_line_id_fkey;

-- Decision 24: machine identifiers compare as bytes. With the database collation
-- (en_US.utf8) every B-tree comparison in a unique index went through locale-aware
-- collation: 3,184 ms against 637 ms to insert 100k orders (J-009). Byte order is also the
-- order Rust sorts these strings in. Each ALTER rebuilds the column's indexes.
ALTER TABLE orders ALTER COLUMN order_id TYPE TEXT COLLATE "C";
ALTER TABLE settlement_lines ALTER COLUMN txn_id TYPE TEXT COLLATE "C";
ALTER TABLE bank_transactions ALTER COLUMN account_ref TYPE TEXT COLLATE "C";

-- exception_key is joined across three tables, so all three change together; the FK has
-- to be dropped while the referenced column's type changes.
ALTER TABLE exception_events DROP CONSTRAINT exception_events_exception_key_fkey;
ALTER TABLE exceptions ALTER COLUMN exception_key TYPE TEXT COLLATE "C";
ALTER TABLE exception_states ALTER COLUMN exception_key TYPE TEXT COLLATE "C";
ALTER TABLE exception_events ALTER COLUMN exception_key TYPE TEXT COLLATE "C";
ALTER TABLE exception_events
    ADD CONSTRAINT exception_events_exception_key_fkey
    FOREIGN KEY (exception_key) REFERENCES exception_states (exception_key);
