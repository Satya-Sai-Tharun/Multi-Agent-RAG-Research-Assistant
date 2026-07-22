# syntax=docker/dockerfile:1

# ─── Builder: compile wheels, nothing else ends up in the final image ────────
FROM python:3.12-slim AS builder

WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential \
    && rm -rf /var/lib/apt/lists/*

COPY requirements.txt .
RUN pip wheel --no-cache-dir --wheel-dir /wheels -r requirements.txt

# ─── Runtime: slim, non-root, no build toolchain ──────────────────────────────
FROM python:3.12-slim AS runtime

# Do not buffer stdout/stderr (structured logs must reach the collector
# immediately) and do not write .pyc files into a read-only-ish image layer.
ENV PYTHONUNBUFFERED=1 \
    PYTHONDONTWRITEBYTECODE=1 \
    PIP_NO_CACHE_DIR=1

WORKDIR /app

RUN groupadd --gid 1000 app && useradd --uid 1000 --gid app --shell /bin/bash --create-home app

COPY --from=builder /wheels /wheels
COPY requirements.txt .
RUN pip install --no-cache-dir --no-index --find-links=/wheels -r requirements.txt \
    && rm -rf /wheels

COPY --chown=app:app . .

# Pre-create runtime data dirs owned by app: docker-compose mounts volumes
# over these (backend_data:/app/chroma_db, ./uploads:/app/uploads), and a
# *new* named volume inherits the mount point's existing ownership -- if we
# didn't create these as `app` first, Docker would create them as root on
# first mount and every write would fail with permission denied.
RUN mkdir -p /app/chroma_db /app/uploads && chown -R app:app /app/chroma_db /app/uploads

USER app

EXPOSE 8000

HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD python -c "import urllib.request,sys; sys.exit(0 if urllib.request.urlopen('http://localhost:8000/api/health', timeout=2).status == 200 else 1)"

CMD ["uvicorn", "main:app", "--host", "0.0.0.0", "--port", "8000"]
