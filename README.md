# ourtab-server

Backend for ourtab, a multi-user expense tracking and splitting app.
Rust, [Axum](https://github.com/tokio-rs/axum), [SeaORM](https://www.sea-ql.org/SeaORM/) 2.0 and PostgreSQL.
The frontend is a separate SvelteKit app that talks to this API.

## Development setup

```sh
cp .env.example .env         # adjust if needed
docker compose up -d         # Postgres 17 on 127.0.0.1:5434
cargo run                    # applies pending migrations, then listens on 127.0.0.1:3000
```

Migrations are also applied automatically on startup.

## Common commands

| Task                                | Command                                                            |
|-------------------------------------|--------------------------------------------------------------------|
| Run the server                      | `cargo run`                                                        |
| Run tests (needs the database)      | `cargo test`                                                       |
| Lint / format                       | `cargo clippy --workspace --all-targets` / `cargo fmt --all`       |
| Create a migration                  | `sea-orm-cli migrate generate <name>`                              |
| Apply / roll back migrations        | `sea-orm-cli migrate up` / `sea-orm-cli migrate down`              |
| Regenerate entities from the schema | `sea-orm-cli generate entity -o src/entities --with-serde serialize --date-time-crate chrono` |

Entities in `src/entities/` are generated. Do not edit them by hand; change the
schema with a migration and regenerate.

## Configuration

All configuration is read from environment variables (`.env` is loaded in development).

| Variable           | Default                  | Purpose                                            |
|--------------------|--------------------------|----------------------------------------------------|
| `DATABASE_URL`     | required                 | Postgres connection string                         |
| `BIND_ADDR`        | `127.0.0.1:3000`         | Listen address                                     |
| `CORS_ORIGINS`     | `http://localhost:5173`  | Comma-separated allowed origins (credentials on)   |
| `SESSION_TTL_DAYS` | `30`                     | Session lifetime                                   |
| `COOKIE_SECURE`    | `false`                  | Set the `Secure` flag on the session cookie. Set to `true` behind HTTPS |
| `RUST_LOG`         | `info`                   | Log filter                                         |

## API

Errors are always JSON: `{"error": {"code": "<code>", "message": "<text>"}}`.

### Auth

Sessions are stored in the database. The client gets an opaque token in the
`ourtab_session` cookie (HttpOnly, SameSite=Lax); the API also accepts it as
`Authorization: Bearer <token>`.

| Method | Path                 | Body                                  | Response                    |
|--------|----------------------|---------------------------------------|-----------------------------|
| POST   | `/api/auth/register` | `{email, display_name, password}`     | `201` user, sets cookie. `409` if the email exists |
| POST   | `/api/auth/login`    | `{email, password}`                   | `200` user, sets cookie. `401` on bad credentials |
| POST   | `/api/auth/logout`   |                                       | `204`, clears cookie        |
| GET    | `/api/auth/me`       |                                       | `200` user, `401` if not signed in |
| GET    | `/health`            |                                       | `200` when the database answers, `503` otherwise |

User objects look like `{id, email, display_name, created_at}`.

## Layout

```
migration/          SeaORM migration crate (workspace member)
src/main.rs         startup: config, db, migrations, server
src/lib.rs          module tree + db connection
src/config.rs       environment configuration
src/state.rs        shared AppState
src/error.rs        AppError -> JSON error responses
src/extract.rs      JSON extractor with JSON-shaped rejections
src/auth/           password hashing, db-backed sessions, CurrentUser extractor
src/routes/         axum routers and handlers
src/entities/       generated SeaORM entities
tests/              integration tests against a real database
```
