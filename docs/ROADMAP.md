# Roadmap

The starting point was Openside's feature set (Node/Express backend, React UI).
The UI was carried over and rebranded. The backend is being rewritten in Rust,
one feature area at a time. The web app's API contract is kept, so each area
lights up as soon as its endpoints land.

## Phase 1: Foundation ✅

- [x] Repo layout: Rust workspace (server and desktop) plus the React app
- [x] Rebrand to CasaTune. Removed marketing pages, pricing/billing UI, GitHub widgets and Clerk.
- [x] Company SSO: Google Workspace and Microsoft Entra ID (OIDC with PKCE), email-domain allowlist, admins
- [x] Sessions: web cookie, desktop bearer token through a deep-link code exchange
- [x] Database schema: users, spaces, participants, recordings, outputs, comments, jobs, streams
- [x] Spaces: create, list, get, look up by code, rename, end, delete
- [x] Join a space and get a LiveKit token (guests included)
- [x] Usage and entitlements report "unlimited" (in-house)
- [x] **Livestreaming API**: saved destinations (YouTube, Facebook, Twitch, custom RTMP) with encrypted keys, go live, stop, add or remove destinations live, change layout, status from the egress webhook
- [x] Tauri desktop shell: deep links, single instance, open in browser
- [x] Docker Compose stack: server, Postgres, LiveKit, Egress, Redis, SeaweedFS (S3)

## Phase 2: Livestream UI ✅

- [x] Settings → **Livestreaming**: add, edit or delete destinations with a platform picker. The key field is write-only, with a link to where each platform shows its key.
- [x] In the studio: a **Go live** button for hosts and co-hosts that opens the Livestream panel. There you pick destinations, layout (speaker, grid or solo) and quality (720p by default, or 1080p when the server has CPU to spare).
- [x] A LIVE badge with a timer for everyone, including guests. It's broadcast through LiveKit room metadata.
- [x] Host panel while live: status, per-destination state with errors, Retry for a failed destination, add or drop destinations, switch layout, and End stream (with a confirmation).
- [x] Ending the call stops the stream (server side)
- [ ] Optional: a countdown before going live, a stream health panel (bitrate, dropped frames), and a preview of what viewers see

## Studio extras ✅

- [x] Host controls: make or dismiss a co-host, turn a guest's mic or camera off (turning back on asks the guest), remove someone from the call
- [x] Backstage: "Hide from stream" in People keeps someone in the call but out of the livestream's picture and sound (stored per participant, so it survives a rejoin); the host can go backstage to produce
- [x] Teleprompter for hosts and co-hosts ("Script" in the toolbar): scrolling script at the top of the stage, only on their own screen, saved per space in the browser

## Phase 3: Recording pipeline (port from Openside)

- [x] Storage service (S3 / SeaweedFS): presigned upload and download URLs (`storage.rs`, signed with `rusty-s3`, no SDK)
- [x] Realtime coordination with Socket.IO (`socketioxide`, compatible with the existing client): start/stop/pause take, countdown, clock sync, upload progress (`realtime.rs`)
- [x] Recording sessions: start, stop, pause/resume, rename, delete, chunk presign and registration, resumable tracks, late-chunk re-finalize (`recordings.rs`)
- [x] Postgres job queue and worker, in the server process at low priority (`worker.rs`)
- [x] Finalize: stitch chunks with ffmpeg into a CFR H.264/AAC MP4 (audio-only: Opus WebM), raw 24-bit PCM into a WAV linked to the person's video, thumbnails
- [x] Per-participant downloads: MP4, WAV, MP3 on demand (`outputs.rs`)
- [x] Maintenance loop: stalled-upload recovery, takes left running after a space ended, chunk cleanup 24 h after a track is finished
- [ ] Separate tracks padded to the same length (the "aligned" variant): a track still starts when its person joined, and recorder restarts are joined back to back
- [x] Everyone in one video (`composite.rs`): made on request from the recordings page, in sync, with the same grid as the livestream and a shared screen shown large. Options for names and for people with their camera off; audio-only takes give one mixed WAV. Its own job loop waits while a livestream or other jobs run.
- [ ] Screen recorder sessions and uploaded videos (hidden in the app until built: `apps/web/src/lib/features.ts`)
- [ ] Share links and comments for recordings (hidden too)
- [ ] LiveKit webhook: participant connection state, abandoned-take recovery
- [ ] Cloud backup recording (RoomComposite egress to S3 storage)

## Phase 4: Library and collaboration

- [x] Server-side search in the command menu: your sessions by title, a take's title, or who was in them (`GET /search`)
- [ ] Share links and threaded comments with timestamps
- [x] Scheduling: sessions for later show on the Calendar with a copy-link button and start when someone joins. With email set up, invitees get a calendar invite and "Invite by email" appears in the call; without it those fields stay hidden. Email goes through a Google Apps Script (`deploy/apps-script`: real Google Calendar events, cancelled when the session is deleted) or SMTP (an .ics attached)
- [x] Planned social posts on the Calendar: the + on a date (or New) offers Session or Social post. A post has platforms, a time and a caption; with email set up its owner gets a reminder when it's due, then marks it as posted (`posts.rs`). CasaTune doesn't publish.
- [ ] Publish posts automatically (YouTube, Facebook): needs Google and Meta developer apps and a finished video to upload
- [x] Webinars (`webinars.rs`): a public sign-up page, then watching on the same page. A live one is made in a normal studio session; viewers join its LiveKit room hidden and receive-only (50 at once, `WEBINAR_MAX_VIEWERS`). On-demand ones and replays play an uploaded video or a finished recording. Sign-ups get their link, a reminder and any changes by email, and the host can download the list.
- [ ] Webinar audience chat and Q&A
- [x] Profile and recording preferences: name, profile picture, recording quality (`/settings/*`)
- [x] Co-hosts must be signed in with a company account (host actions need one), so a guest can't be made co-host
- [ ] Remove remaining Openside-era UI that doesn't apply: plan/usage widgets and the onboarding survey (the plan and self-host settings pages are already gone)

## Phase 5: Desktop superpowers

- [ ] Local recording to disk as a backup to cloud uploads
- [ ] System-audio capture for soundboards and music beds
- [ ] Global hotkeys: mute, start/stop recording, go live
- [ ] Auto-update and signed installers

## Later ideas

- Editor (trim, multitrack timeline, captions)
- Transcription and show notes
- Scenes and overlays for the stream (lower thirds, logos), using a custom egress template
- Restream to more platforms through SRT
