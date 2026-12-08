-- Payables: approved purchase invoices from invoice-extractor (DOCUMENTATION §7.9).
-- They arrive through the extractor's outbox, which may deliver a payable more than once,
-- so the bill key is unique and POST /payables is idempotent on it. Matching payables
-- against bank debits is week 5.
CREATE TABLE payables (
    id                  BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    supplier_gstin      TEXT COLLATE "C" NOT NULL
        CHECK (supplier_gstin ~ '^[0-9]{2}[A-Z]{5}[0-9]{4}[A-Z][1-9A-Z]Z[0-9A-Z]$'),
    supplier_name       TEXT NOT NULL CHECK (char_length(supplier_name) BETWEEN 1 AND 200),
    -- Normalised by the sender: uppercase, no spaces, letters, digits, '-' and '/'.
    invoice_no          TEXT COLLATE "C" NOT NULL
        CHECK (invoice_no ~ '^[A-Z0-9/-]{1,16}$'),
    invoice_date        DATE NOT NULL,
    financial_year      TEXT COLLATE "C" NOT NULL CHECK (financial_year ~ '^[0-9]{4}-[0-9]{2}$'),
    total_paise         BIGINT NOT NULL CHECK (total_paise >= 0),
    source_invoice_id   BIGINT NOT NULL,  -- extractor.invoices.id; no FK across services
    received_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- A supplier may not reuse an invoice number within a financial year: one payable per bill.
    CONSTRAINT payables_bill_key UNIQUE (supplier_gstin, financial_year, invoice_no)
);
