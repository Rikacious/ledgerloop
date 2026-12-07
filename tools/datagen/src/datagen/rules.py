"""Business rules shared by the generator and the anomaly injector.

These mirror the merchant's contract with the gateway; the recon engine's fee check (week 2)
must implement exactly the same rounding rule.
"""

from datetime import timedelta, timezone

from datagen.money import div_round_half_up

IST = timezone(timedelta(hours=5, minutes=30))

METHODS = ("upi", "card", "netbanking", "wallet")
METHOD_WEIGHTS = (60, 25, 10, 5)
# Contracted merchant discount rate, in basis points (1 bps = 0.01%).
MDR_BPS = {"upi": 0, "card": 200, "netbanking": 190, "wallet": 180}
SETTLEMENT_LAG_DAYS = {"upi": 1, "card": 2, "netbanking": 2, "wallet": 2}
GST_ON_FEE_PERCENT = 18
# A settlement later than T+3 counts as delayed.
MAX_SETTLEMENT_LAG_DAYS = 3

GATEWAY_NARRATION = "NEFT CR-DEMOPG PAYMENTS PVT LTD"
GATEWAY_DEBIT_NARRATION = "NEFT DR-DEMOPG PAYMENTS REFUND RECOVERY"


def fee_for(gross_paise: int, mdr_bps: int) -> tuple[int, int]:
    """(fee, gst_on_fee) in paise. The project's single rounding rule: half-up, once per txn."""
    fee = div_round_half_up(gross_paise * mdr_bps, 10_000)
    gst = div_round_half_up(fee * GST_ON_FEE_PERCENT, 100)
    return fee, gst


def expected_fee(gross_paise: int, method: str) -> tuple[int, int]:
    """Contracted (fee, gst_on_fee) for a payment."""
    return fee_for(gross_paise, MDR_BPS[method])
