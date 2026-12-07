"""Placeholder test so the Python CI job has something to run before week 1."""

import datagen


def test_package_imports() -> None:
    assert datagen.__version__ == "0.1.0"
