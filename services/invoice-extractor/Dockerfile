# invoice-extractor image. Build context is the repo root, because the uv workspace's lock
# file lives there:  docker build -f services/invoice-extractor/Dockerfile .
# Only the files whitelisted in Dockerfile.dockerignore are sent to the builder.

FROM python:3.11-slim AS build
COPY --from=ghcr.io/astral-sh/uv:0.13.13 /uv /bin/uv
ENV UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy UV_PYTHON_DOWNLOADS=never
WORKDIR /app
# Dependencies first, in their own layer: they change far less often than the code.
# uv checks the lock against every workspace member, so their pyproject files come too.
COPY pyproject.toml uv.lock ./
COPY tools/datagen/pyproject.toml tools/datagen/pyproject.toml
COPY tools/eval/pyproject.toml tools/eval/pyproject.toml
COPY services/invoice-extractor/pyproject.toml services/invoice-extractor/pyproject.toml
RUN uv sync --locked --no-dev --package invoice-extractor --no-install-workspace
COPY services/invoice-extractor services/invoice-extractor
# --no-editable: the package goes into site-packages, so the runtime stage needs no sources.
RUN uv sync --locked --no-dev --package invoice-extractor --no-editable

FROM python:3.11-slim
RUN useradd --uid 10001 --no-create-home app
COPY --from=build /app/.venv /app/.venv
COPY services/invoice-extractor/migrations /app/migrations
ENV PATH=/app/.venv/bin:$PATH MIGRATIONS_DIR=/app/migrations PORT=8090 PYTHONUNBUFFERED=1
USER app
EXPOSE 8090
CMD ["invoice-extractor"]
