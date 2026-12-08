"""Run the service: uv run invoice-extractor (PORT, default 8090; settings from the environment)."""

import asyncio
import logging
import os
import sys

import uvicorn

from invoice_extractor.api.app import create_app
from invoice_extractor.config import Settings


def loop_factory():
    """psycopg's async mode can't use Windows' default Proactor loop; Linux is unaffected."""
    return asyncio.SelectorEventLoop() if sys.platform == "win32" else asyncio.new_event_loop()


def main() -> None:
    logging.basicConfig(
        level=os.environ.get("LOG_LEVEL", "INFO"),
        format="%(asctime)s %(levelname)s %(name)s %(message)s",
    )
    app = create_app(Settings.from_env())
    config = uvicorn.Config(
        app, host=os.environ.get("HOST", "0.0.0.0"), port=int(os.environ.get("PORT", "8090"))
    )
    with asyncio.Runner(loop_factory=loop_factory) as runner:
        runner.run(uvicorn.Server(config).serve())


if __name__ == "__main__":
    main()
