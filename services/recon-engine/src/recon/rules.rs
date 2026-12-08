//! Contract terms with the gateway, and the tolerances the matcher applies.
//!
//! These mirror `tools/datagen/src/datagen/rules.py`. Keeping the two in step by hand is a
//! known duplication; a per-merchant contracts table is listed as future work.

/// Contracted merchant discount rate per payment method, in basis points (1 bps = 0.01%).
pub fn mdr_bps(method: &str) -> Option<i64> {
    match method {
        "upi" => Some(0),
        "card" => Some(200),
        "netbanking" => Some(190),
        "wallet" => Some(180),
        _ => None,
    }
}

/// GST charged on the gateway's fee.
pub const GST_ON_FEE_PERCENT: i64 = 18;

/// A payment settled more than this many days after the order's business date is delayed.
/// Contracted lags are T+1 (UPI) and T+2 (others); T+3 is the agreed grace limit.
pub const MAX_SETTLEMENT_LAG_DAYS: i64 = 3;

/// Bank rows whose narration contains this are gateway payouts or recoveries. Everything else
/// on the statement (rent, payroll, vendors) is outside the scope of settlement matching.
pub const GATEWAY_NARRATION_MARKER: &str = "DEMOPG";

/// Integer division rounding a remainder of exactly half (or more) up. Non-negative inputs
/// only: fees are always computed on positive amounts.
pub fn div_round_half_up(numerator: i64, denominator: i64) -> i64 {
    debug_assert!(numerator >= 0 && denominator > 0);
    (numerator + denominator / 2) / denominator
}

/// `(fee, gst)` in paise for a gross amount at a rate. The single rounding rule of
/// DOCUMENTATION §7.4: round once per transaction, half up, integers only.
pub fn fee_for(gross_paise: i64, mdr_bps: i64) -> (i64, i64) {
    let fee = div_round_half_up(gross_paise * mdr_bps, 10_000);
    let gst = div_round_half_up(fee * GST_ON_FEE_PERCENT, 100);
    (fee, gst)
}

/// Stage 4 (DOCUMENTATION §7.3): the subset search gives up on a bank row with more
/// candidate batches than this. Meet-in-the-middle at 30 items enumerates 2 × 2^15 sums;
/// with 3 payout cycles a day and a 3-day window a row normally has under 10 candidates.
pub const MAX_SUBSET_CANDIDATES: usize = 30;

/// How strict the matcher is. Defaults are documented in DOCUMENTATION §7.2 / §7.4.
#[derive(Debug, Clone)]
pub struct Tolerances {
    /// `excess_fee` is raised only when (fee + gst) exceeds the expected amount by more than
    /// this. Absorbs a one-paisa difference if a gateway rounds GST differently.
    pub fee_paise: i64,
    /// Fallback batch matching (no UTR) accepts a difference up to this share of the batch...
    pub batch_bps: i64,
    /// ...or this absolute amount, whichever is larger.
    pub batch_min_paise: i64,
    /// A bank row without a UTR may be dated this many days after the batch's `settled_on`.
    pub window_days: i64,
}

impl Default for Tolerances {
    fn default() -> Self {
        Self {
            fee_paise: 1,
            batch_bps: 100,
            batch_min_paise: 100,
            window_days: 2,
        }
    }
}

impl Tolerances {
    /// Largest |bank amount − batch net| accepted by the tolerance pass for this batch.
    pub fn batch_tolerance(&self, batch_net_paise: i64) -> i64 {
        (batch_net_paise.abs() * self.batch_bps / 10_000).max(self.batch_min_paise)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worked_example_from_the_documentation() {
        // §7.4: a ₹1,499.00 card payment at 200 bps.
        assert_eq!(fee_for(149_900, 200), (2_998, 540));
        // UPI has no MDR, so no fee and no GST.
        assert_eq!(fee_for(149_900, 0), (0, 0));
    }

    #[test]
    fn rounds_half_up() {
        assert_eq!(div_round_half_up(149, 100), 1);
        assert_eq!(div_round_half_up(150, 100), 2);
        assert_eq!(div_round_half_up(151, 100), 2);
        assert_eq!(div_round_half_up(0, 100), 0);
    }

    #[test]
    fn batch_tolerance_has_a_floor() {
        let t = Tolerances::default();
        assert_eq!(t.batch_tolerance(2_547_628), 25_476); // 1% of ₹25,476.28
        assert_eq!(t.batch_tolerance(-56_300), 563); // sign doesn't matter
        assert_eq!(t.batch_tolerance(5_000), 100); // ₹1 floor
    }
}
