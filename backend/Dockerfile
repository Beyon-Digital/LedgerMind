FROM python:3.12-slim
COPY --from=ghcr.io/astral-sh/uv:0.11.2 /uv /uvx /bin/
WORKDIR /app
ENV UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy
ENV PYTHONPATH=/app/src
RUN apt-get update && apt-get install -y --no-install-recommends \
    postgresql-client \
    && rm -rf /var/lib/apt/lists/*
COPY pyproject.toml uv.lock* ./
RUN uv sync --frozen || uv sync
COPY src ./src
RUN echo '#!/bin/bash\ncd /app/src\nexec /app/.venv/bin/uvicorn main:app --host 0.0.0.0 --port 9091' > /app/start.sh && chmod +x /app/start.sh
CMD ["/app/start.sh"]
