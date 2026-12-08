"""GSTIN: India's 15-character GST identification number.

    27  AAPFU0939F  1  Z  V
    ^state ^PAN    ^n ^  ^check character

- 2-digit state code (the table below);
- the holder's PAN: 5 letters, 4 digits, 1 letter;
- the entity number for that PAN in that state: 1-9, then A-Z;
- the letter Z (other letters mark special registrations, which this service doesn't accept);
- a mod-36 check character over the first 14 characters.

Kept separate from tools/datagen's copy on purpose: the validator must not share code with
the generator that produces its answer key, or a shared bug would pass every test.
"""

import re

CHARSET = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"  # a character's value is its index

GSTIN_RE = re.compile(r"^[0-9]{2}[A-Z]{5}[0-9]{4}[A-Z][1-9A-Z]Z[0-9A-Z]$")

# GST state and union-territory codes. 25 (Daman and Diu) merged into 26 in 2020 and 28
# (undivided Andhra Pradesh) was replaced by 37, but old registrations still carry them.
# 97 is "Other Territory", 99 "Centre Jurisdiction".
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


def normalize(gstin: str) -> str:
    """Uppercase and drop spaces: invoices print GSTINs in either case, sometimes spaced."""
    return "".join(gstin.split()).upper()


def check_character(first14: str) -> str:
    """Each character's value is multiplied by 1 or 2 alternately (starting with 1); each
    product adds (product // 36) + (product % 36); the check value is (36 - sum % 36) % 36."""
    if len(first14) != 14 or any(c not in CHARSET for c in first14):
        raise ValueError(f"need 14 characters from 0-9A-Z, got {first14!r}")
    total = 0
    for i, c in enumerate(first14):
        product = CHARSET.index(c) * (2 if i % 2 else 1)
        total += product // 36 + product % 36
    return CHARSET[(36 - total % 36) % 36]


def gstin_problem(gstin: str) -> str | None:
    """None if the GSTIN is valid, otherwise what is wrong with it, in words."""
    g = normalize(gstin)
    if len(g) != 15:
        return f"{len(g)} characters, expected 15"
    if not GSTIN_RE.match(g):
        return "not in the form 99AAAAA9999A9Z9 (state, PAN, entity number, Z, check)"
    expected = check_character(g[:14])
    if g[14] != expected:
        return f"check character is {g[14]}, expected {expected}"
    return None


def state_of(gstin: str) -> str:
    """The 2-digit state code a GSTIN starts with (not validated)."""
    return normalize(gstin)[:2]
