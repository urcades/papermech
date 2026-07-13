# Stage 1 — client (vite → client/dist)
FROM node:22-slim AS client
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci
COPY vite.config.ts tsconfig.json ./
COPY client ./client
RUN npm run build

# Stage 2 — server (bogkit crates come in as pinned git deps)
FROM rust:1-slim AS server
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY server ./server
RUN cd server && cargo build --release

# Stage 3 — runtime
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends libssl3 ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=server /app/server/target/release/papermech-server /app/
COPY --from=client /app/client/dist /app/dist
ENV MECH_STATIC=/app/dist MECH_PORT=8080 MECH_DB=/data/papermech.db
EXPOSE 8080
CMD ["/app/papermech-server"]
