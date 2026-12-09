# CasaTune

CasaTune is our in-house studio for recording podcasts and livestreaming them.
You open a studio, invite guests with a link, and each person's camera and mic
are recorded at full quality on their own machine. While the show is on, you
can stream it to YouTube, Facebook, Twitch or any RTMP server.

It runs as a **website** and as a **desktop app** (Windows, macOS and Linux).
Both use the same interface.

## How it fits together

```
 Browser / Desktop app (React UI)
   │  REST + cookie / bearer token          WebRTC audio & video
   ▼                                        ▼
 casatune-server (Rust, Axum) ──tokens──▶ LiveKit ──▶ Egress ──RTMP──▶ YouTube / Facebook / Twitch / custom
   │                                                    
   ├── Postgres  (users, spaces, recordings, streams, job queue)
   └── SeaweedFS / S3 (recordings)
```

| Folder | What it is |
|---|---|
| [`crates/server`](crates/server) | Rust API server. Handles SSO login, spaces, LiveKit tokens and livestreaming. In production it also serves the web app. |
| [`apps/web`](apps/web) | React 19 + Vite web app (the studio UI). |
| [`apps/desktop`](apps/desktop) | Tauri 2 desktop shell around the same UI. Adds `casatune://` deep links for sign-in. |
| [`deploy`](deploy) | Docker Compose for self-hosting: server, Postgres, LiveKit, Egress, Redis and SeaweedFS (S3 storage). |
| [`docs`](docs) | Architecture notes and the roadmap. |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the details and
[docs/ROADMAP.md](docs/ROADMAP.md) for what's done and what's next.

## Local development

You need Rust (stable), Node 22+, Postgres 15+ and
[LiveKit server](https://docs.livekit.io/home/self-hosting/local/) for calls.

```powershell
# 1. Database
createdb casatune            # or use the postgres service from deploy/

# 2. Server (runs migrations on start)
Copy-Item crates/server/.env.example crates/server/.env   # then fill it in
cargo run -p casatune-server

# 3. LiveKit, in another terminal (dev keys: devkey / secret)
livekit-server --dev

# 4. Web app: http://localhost:3000
cd apps/web; npm install; npm run dev

# 5. Desktop app (starts the web dev server itself)
cd apps/desktop; npm install; npm run dev
```

Signing in needs a Google or Microsoft OAuth client. Register this redirect
URI: `http://localhost:3000/api/auth/callback/google` (or `/microsoft`).

To livestream locally you also need LiveKit Egress, which needs Docker and
Redis. The easiest way to get it is the compose stack in `deploy/`.

## Tests

```powershell
cargo test -p casatune-server
cd apps/web; npx tsc -b
```

## Self-hosting

```powershell
Copy-Item deploy/.env.example deploy/.env   # fill it in
docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d --build
```

Point three names at the server and set them in `deploy/.env`: the app
(`APP_DOMAIN`), calls (`LIVEKIT_DOMAIN`) and recording files (`FILES_DOMAIN`).
With no domain yet, `sslip.io` names work, e.g. `studio.203-0-113-10.sslip.io`.

For HTTPS, either add `--profile caddy` to the command above (the bundled Caddy
gets certificates automatically; needs ports 80 and 443 free), or, if the
server already runs nginx, follow [deploy/nginx.conf.example](deploy/nginx.conf.example).

Open TCP 80, 443 and 7881, and UDP 443 and 50000–50100, in the server's firewall.

### Email invites (optional)

The easiest way is a Google Apps Script in your Google account: no mail password on the server, and scheduled sessions become Google Calendar invites (cancelled if you delete the session). Follow [deploy/apps-script/README.md](deploy/apps-script/README.md). A mail server (`SMTP_URL`, `SMTP_FROM` in `deploy/.env`) works too.

With email set up, the Schedule form gets an invitee field and calls get "Invite by email". Without it, everything else works and people share the link instead.

### Backups

[deploy/backup.sh](deploy/backup.sh) dumps the database, snapshots the
recordings and copies `deploy/.env` into `/var/backups/casatune`, keeping 14
days. Run it nightly from cron, at a quiet hour in server time (usually UTC):

```sh
echo '30 19 * * * root /opt/casatune/deploy/backup.sh >> /var/log/casatune-backup.log 2>&1' > /etc/cron.d/casatune-backup
```

Those copies live on the same disk, so also copy `/var/backups/casatune` to
another machine or bucket. Restore steps are at the top of the script.

## License

Proprietary, for internal use. Some third-party code is included under its own
license; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
