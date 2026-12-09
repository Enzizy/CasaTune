# CasaTune architecture

## Goals

- **Studio-quality recording.** Each participant records locally at full quality and uploads in chunks while recording. A bad connection lowers the live call quality, but never the recording.
- **Livestreaming.** Push the mixed show to several platforms at once, and add or drop platforms mid-show.
- **Two clients, one UI.** The website and the desktop app share `apps/web`.
- **Self-hosted, in-house.** Company SSO, no billing, no per-minute vendor fees.

## Components

### `crates/server`: Rust API (Axum + sqlx + Postgres)

One binary. In production it serves the API under `/api` and the built web app
for every other path (SPA fallback to `index.html`).

| Module | Responsibility |
|---|---|
| `config.rs` | All settings come from environment variables (see `.env.example`). |
| `sso.rs` | OpenID Connect login with Google Workspace and Microsoft Entra ID. Uses PKCE, a nonce, an email-domain allowlist, a web session cookie and the desktop one-time-code exchange. |
| `auth.rs` | `Auth` / `MaybeAuth` extractors. A session comes from the `casatune_session` cookie or from `Authorization: Bearer`. Only SHA-256 hashes of tokens are stored. |
| `users.rs` | Creates or updates a user on each SSO sign-in. Serves `/auth/me`. |
| `spaces.rs` | Spaces (studios): create, list, look up by join code, end. Joining issues a LiveKit token. |
| `livekit.rs` | Access tokens and the Egress client (start, update or stop streams). |
| `streams.rs` | Saved stream destinations (keys encrypted with AES-256-GCM) and going live from a space. |
| `misc.rs` | Health check, usage stubs (nothing is metered in-house) and the LiveKit webhook (signature-checked). |
| `migrations/` | SQL schema, applied automatically at startup. |

Response envelope: `{ "success": bool, "data": ..., "message": string }`.
The web app already expects this envelope.

### `apps/web`: React UI

React 19, Vite, Tailwind, TanStack Query and LiveKit components. Auth lives in
`src/lib/session.ts` and `src/hooks/useAuth.ts`. The browser keeps no token:
the server sets an HttpOnly cookie. In the desktop app, `src/lib/desktop.ts`
supplies a bearer token instead.

### `apps/desktop`: Tauri 2

The desktop app bundles the same UI. Rust-side extras:
- **Deep links (`casatune://`).** Google and Microsoft refuse sign-in inside embedded webviews, so desktop login works like this:
  1. The app opens the system browser at `/api/auth/login?client=desktop`.
  2. The server finishes SSO and redirects to `casatune://auth/callback?code=…`.
  3. The OS hands that link to the app, which emits a `deep-link` event to the UI.
  4. The UI posts the code to `/api/auth/desktop/exchange` and gets a bearer token back.
- **Single instance**, so the deep link reaches the window that's already open.
- **`open_external`**, which opens http(s) links in the real browser.

Later, the desktop app is the place for features a browser can't do well:
writing recordings straight to local disk, global hotkeys, and system audio
capture.

### Media: LiveKit + Egress

- **LiveKit server** (SFU) carries the live call. The CasaTune server mints a
  per-participant JWT. Hosts and co-hosts get `roomAdmin`.
- **Livestreaming:** `POST /api/space/{id}/stream/start` starts a RoomComposite egress. Egress renders the room in headless Chrome using our own layout page (`apps/web/stream-layout.html`, set by `EGRESS_TEMPLATE_URL`; LiveKit's built-in layouts when unset), encodes it (H.264 with AAC audio, 2 s keyframes, as RTMP platforms require) and pushes it to every destination URL. `UpdateStream` adds or removes destinations live. Egress status comes back through the LiveKit webhook into `live_streams`. If Egress fails before the stream ever went live (usually it couldn't open its browser within 20 seconds), the webhook handler restarts it once with the same destinations. `deploy/egress/Dockerfile` prebuilds Chrome's font cache, the main cause of slow first launches. The server also writes `{"casatune":{"live":…}}` into the LiveKit room metadata when a stream starts or stops. Every participant's client gets that change, which is how guests see the LIVE badge without calling the stream API. The layout page reads the same metadata for its layout and the "show people with camera off" option, so changing either while live doesn't restart the stream. Preview it with `/stream-layout.html?demo=1`.
- **Recording:** the host starts a take with `POST /api/recording/session/start`; the server tells every participant over Socket.IO (`recording-started`, with a 3 s synced countdown and a server-clock start instant from `time:sync`). Each browser records its own camera/mic (and screen) with MediaRecorder, plus raw 24-bit PCM from the mic, and uploads few-second chunks straight to storage with presigned PUT URLs, registering each one with the API. A track is complete when every chunk it reported has landed; the in-process worker then builds the finished file with ffmpeg (CFR H.264/AAC MP4 at the take's frame rate and resolution cap, or Opus WebM for audio-only; PCM becomes a WAV attached to the person's video) and a `final_outputs` row the dashboard lists. Other download formats are transcoded on first request. A maintenance pass every minute builds stalled uploads from what arrived, stops takes whose space ended, and deletes chunks 24 h after a track is finished. ffmpeg runs one job at a time under `nice` with `FFMPEG_THREADS` (default 2).

### Data

Postgres holds everything, including the background job queue (`jobs` table,
`FOR UPDATE SKIP LOCKED`). That replaces Openside's Redis/BullMQ, so CasaTune
itself needs no Redis. Redis exists in the compose stack only because LiveKit
Egress requires it.

Recordings go to S3-compatible storage (SeaweedFS when self-hosted) under
`spaces/{space}/sessions/{take}/{participant}/{track}/`. Browsers upload and
download directly with presigned URLs signed for `S3_PUBLIC_ENDPOINT`; the
server uses `S3_ENDPOINT` inside the Docker network.

## Security notes

- Session and desktop tokens are 256-bit random values. The database stores only their SHA-256 hashes.
- Stream keys are encrypted with AES-256-GCM using `ENCRYPTION_KEY`, and the API only returns the last four characters. Rotating the key means re-entering every saved stream key.
- SSO checks: state (CSRF), nonce, PKCE, an email-domain allowlist, and `email_verified` for Google. Microsoft requires a single tenant.
- `return_to` only accepts same-site paths (no open redirect).
- The LiveKit webhook is verified with LiveKit's signed JWT and a body hash.
- Guests can join a live space with only a display name, which matches the Openside behaviour. They can't create spaces, go live or see the library.
