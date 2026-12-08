"""Records the generator produces. Money fields are integer paise.

These are mutable on purpose: anomaly injection (step 2) edits generated records in place.
"""

from dataclasses import dataclass
from datetime import date, datetime


@dataclass(slots=True)
class Order:
    order_id: str
    created_at: datetime  # timezone-aware, IST
    customer_ref: str
    amount_paise: int
    payment_method: str
    payment_id: str
    status: str  # paid | refunded | partially_refunded
    refunded_paise: int


@dataclass(slots=True)
class Refund:
    """Internal: a refund the store issued. Becomes a negative settlement line."""

    txn_id: str
    payment_id: str
    order_id: str
    method: str
    amount_paise: int
    refunded_at: datetime


@dataclass(slots=True)
class SettlementLine:
    settlement_id: str
    settlement_utr: str
    settled_on: date
    txn_type: str  # payment | refund
    txn_id: str
    payment_id: str
    order_ref: str
    txn_at: datetime
    method: str
    gross_paise: int
    fee_paise: int
    gst_paise: int
    net_paise: int


@dataclass(slots=True)
class Batch:
    """One gateway payout: all settlement lines sharing a settlement_id."""

    settlement_id: str
    settlement_utr: str
    settled_on: date
    net_paise: int


@dataclass(slots=True)
class BankRow:
    txn_date: date
    value_date: date
    narration: str
    ref_no: str  # UTR / bank reference; may be blank
    debit_paise: int
    credit_paise: int
    balance_paise: int


@dataclass(slots=True)
class Payout:
    """Answer key for one gateway bank row: which batches it pays (empty for an orphan).

    A single payout pays one batch; a sweep pays several. amount_paise is signed: a refund
    recovery debit is negative.
    """

    bank_date: date
    amount_paise: int
    bank_ref: str
    settlement_ids: tuple[str, ...]
