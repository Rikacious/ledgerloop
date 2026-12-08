"""GSTIN: India's 15-character GST identification number.

Layout: 2-digit state code, the holder's 10-character PAN, an entity number (1-9, then A-Z),
the letter Z, and a check character:

    27  AAPFU0939F  1  Z  V
    ^st ^PAN        ^n ^  ^check

The check character is a mod-36 checksum over the first 14 characters (the GSTN algorithm):
each character's value (0-9, A=10 ... Z=35) is multiplied by 1 or 2 alternately, starting
with 1; each product contributes (product // 36) + (product % 36); the check value is
(36 - sum % 36) % 36.
"""

import random
import string

CHARSET = string.digits + string.ascii_uppercase  # value of a character = its index

# GST state and union-territory codes. 25 (Daman and Diu) merged into 26 in 2020, and 28
# (undivided Andhra Pradesh) was replaced by 37, but both still appear on old registrations.
STATE_CODES: dict[str, str] = {
    "01": "Jammu and Kashmir",
    "02": "Himachal Pradesh",
    "03": "Punjab",
    "04": "Chandigarh",
    "05": "Uttarakhand",
    "06": "Haryana",
    "07": "Delhi",
    "08": "Rajasthan",
    "09": "Uttar Pradesh",
    "10": "Bihar",
    "11": "Sikkim",
    "12": "Arunachal Pradesh",
    "13": "Nagaland",
    "14": "Manipur",
    "15": "Mizoram",
    "16": "Tripura",
    "17": "Meghalaya",
    "18": "Assam",
    "19": "West Bengal",
    "20": "Jharkhand",
    "21": "Odisha",
    "22": "Chhattisgarh",
    "23": "Madhya Pradesh",
    "24": "Gujarat",
    "25": "Daman and Diu",
    "26": "Dadra and Nagar Haveli and Daman and Diu",
    "27": "Maharashtra",
    "28": "Andhra Pradesh (before 2014)",
    "29": "Karnataka",
    "30": "Goa",
    "31": "Lakshadweep",
    "32": "Kerala",
    "33": "Tamil Nadu",
    "34": "Puducherry",
    "35": "Andaman and Nicobar Islands",
    "36": "Telangana",
    "37": "Andhra Pradesh",
    "38": "Ladakh",
    "97": "Other Territory",
    "99": "Centre Jurisdiction",
}


def check_char(first14: str) -> str:
    """The GSTIN check character for the first 14 characters."""
    if len(first14) != 14 or any(c not in CHARSET for c in first14):
        raise ValueError(f"need 14 characters from 0-9A-Z, got {first14!r}")
    total = 0
    for i, c in enumerate(first14):
        product = CHARSET.index(c) * (1 if i % 2 == 0 else 2)
        total += product // 36 + product % 36
    return CHARSET[(36 - total % 36) % 36]


def make_gstin(rng: random.Random, state_code: str, entity: str = "C") -> str:
    """A well-formed GSTIN with a correct check character. `entity` is the PAN's 4th letter
    (C company, F firm, P individual...). The PAN part is random, so it belongs to nobody."""
    letters = string.ascii_uppercase
    pan = (
        "".join(rng.choice(letters) for _ in range(3))
        + entity
        + rng.choice(letters)
        + "".join(rng.choice(string.digits) for _ in range(4))
        + rng.choice(letters)
    )
    first14 = f"{state_code}{pan}1Z"
    return first14 + check_char(first14)


def with_wrong_check(gstin: str) -> str:
    """The same GSTIN with a different (therefore wrong) check character."""
    right = gstin[-1]
    wrong = CHARSET[(CHARSET.index(right) + 7) % 36]
    return gstin[:-1] + wrong
