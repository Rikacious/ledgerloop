-- The taxable value (before GST), so payable matching can recognise a payment made net of
-- TDS, which is deducted on the taxable value (DOCUMENTATION §7.10). Nullable: payables
-- sent before the extractor included it have none, and only the TDS rule needs it.
ALTER TABLE payables
    ADD COLUMN taxable_paise BIGINT
        CONSTRAINT payables_taxable_paise_check
        CHECK (taxable_paise >= 0 AND taxable_paise <= total_paise);
