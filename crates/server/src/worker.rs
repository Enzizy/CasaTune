//! Background media work, run inside the server process from a Postgres job
//! queue (the `jobs` table: no Redis).
//!
//! * `finalize`: stitch a track's uploaded chunks into one finished file. Video
//!   becomes a constant-frame-rate H.264/AAC MP4 (browser recordings are
//!   variable-rate, which drifts lip-sync), audio-only tracks become Opus WebM,
//!   and the lossless PCM track becomes a 24-bit WAV linked to the person's
//!   video. Each finished track becomes a downloadable `final_outputs` row.
//! * `transcode`: make another download format (MP3, WAV...) on first request.
//! * `composite`: everyone in one video (see composite.rs).
//!
//! One job at a time, under `nice`, with capped ffmpeg threads: the server is
//! shared with other apps, and finished files can wait a few minutes. Combined
//! videos can take as long as the recording itself, so they have their own loop
//! and step aside for the other jobs.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, process::Command};

use crate::{
    composite::{self, Part},
    recordings::{SESSION_COLS, Session, TRACK_COLS, Track},
    state::{AppState, new_id},
    storage::Storage,
};

#[derive(sqlx::FromRow)]
struct Chunk {
    sequence_number: i32,
    asset_key: String,
    start_ms: i64,
    size_bytes: i64,
    sample_rate: Option<i32>,
    bit_depth: Option<i32>,
    channel_count: Option<i32>,
}

/// A run of chunks in one container, from one recorder.
struct RawPart {
    path: PathBuf,
    /// On the track's own clock.
    start_ms: i64,
}

const FINALIZE: &str = "finalize";
const TRANSCODE: &str = "transcode";
const COMPOSITE: &str = "composite";
/// PCM chunks further than this from where the last one ended start a new part.
const PCM_BREAK_MS: i64 = 100;
/// A part whose brightest spot (0-255) stays under this is a camera that's off:
/// the recorder films black instead.
const BLACK_LEVEL: f64 = 24.0;
/// Uploads that stopped this long ago are built from whatever arrived.
const STALE_UPLOAD_MINUTES: i32 = 10;
/// Chunks are kept this long after their track is finished, so a straggler can
/// still rebuild it; then only the finished file stays.
const CHUNK_RETENTION_HOURS: i32 = 24;

pub fn spawn(st: AppState) {
    let worker = st.clone();
    tokio::spawn(async move {
        // A restart leaves "running" jobs nobody runs.
        if let Err(e) = sqlx::query("UPDATE jobs SET status = 'queued', locked_at = NULL WHERE status = 'running'")
            .execute(&worker.db)
            .await
        {
            tracing::error!(error = %e, "resetting running jobs failed");
        }
        let composites = worker.clone();
        tokio::spawn(async move {
            loop {
                match next_job(&composites, true).await {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(e) => tracing::error!(error = ?e, "composite loop error"),
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        });
        loop {
            match next_job(&worker, false).await {
                Ok(true) => continue,
                Ok(false) => {}
                Err(e) => tracing::error!(error = ?e, "job loop error"),
            }
            let _ = tokio::time::timeout(Duration::from_secs(5), worker.worker_wake.notified()).await;
        }
    });
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            if let Err(e) = maintenance(&st).await {
                tracing::error!(error = ?e, "recording maintenance failed");
            }
        }
    });
}

// ── Queue ────────────────────────────────────────────────────────────────

async fn enqueue(st: &AppState, queue: &str, payload: Value, delay_secs: i64, max_attempts: i32) -> Result<()> {
    // One queued job per payload is enough (one may also be running).
    sqlx::query(
        "INSERT INTO jobs (queue, payload, run_at, max_attempts)
         SELECT $1, $2, now() + make_interval(secs => $3), $4
          WHERE NOT EXISTS (SELECT 1 FROM jobs WHERE queue = $1 AND payload = $2 AND status = 'queued')",
    )
    .bind(queue)
    .bind(&payload)
    .bind(delay_secs as f64)
    .bind(max_attempts)
    .execute(&st.db)
    .await?;
    st.worker_wake.notify_one();
    Ok(())
}

pub async fn enqueue_finalize(st: &AppState, track_id: &str, delay_secs: i64) -> crate::error::ApiResult<()> {
    enqueue(st, FINALIZE, json!({ "recordingId": track_id }), delay_secs, 3).await?;
    Ok(())
}

pub async fn enqueue_transcode(st: &AppState, source: &str, target: &str, format: &str) -> Result<()> {
    enqueue(st, TRANSCODE, json!({ "source": source, "target": target, "format": format }), 0, 2).await
}

pub async fn enqueue_composite(st: &AppState, output_id: &str) -> Result<()> {
    enqueue(st, COMPOSITE, json!({ "outputId": output_id }), 0, 3).await
}

/// Queue every finished upload of a take and update the take's status. Never
/// fails the caller: a hiccup here is retried by the maintenance pass.
pub async fn check_session(st: &AppState, session_id: &str) {
    let run = async {
        let ready: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM participant_recordings
              WHERE recording_session_id = $1 AND is_complete AND status = 'UPLOADED'",
        )
        .bind(session_id)
        .fetch_all(&st.db)
        .await?;
        for id in ready {
            enqueue(st, FINALIZE, json!({ "recordingId": id }), 0, 3).await?;
        }
        settle_session(st, session_id).await
    };
    if let Err(e) = run.await {
        tracing::error!(error = ?e, session_id, "recording check failed");
    }
}

/// Claim and run one due job: a combined video, or anything else. `Ok(false)`
/// when there was none.
async fn next_job(st: &AppState, composites: bool) -> Result<bool> {
    let job: Option<(i64, String, Value, i32, i32)> = sqlx::query_as(
        "UPDATE jobs SET status = 'running', locked_at = now(), attempts = attempts + 1
          WHERE id = (SELECT id FROM jobs WHERE status = 'queued' AND run_at <= now()
                         AND (queue = $1) = $2
                       ORDER BY run_at, id LIMIT 1 FOR UPDATE SKIP LOCKED)
          RETURNING id, queue, payload, attempts, max_attempts",
    )
    .bind(COMPOSITE)
    .bind(composites)
    .fetch_optional(&st.db)
    .await?;
    let Some((id, queue, payload, attempts, max_attempts)) = job else {
        return Ok(false);
    };
    let started = std::time::Instant::now();
    let result = match queue.as_str() {
        FINALIZE => {
            let track_id = payload["recordingId"].as_str().unwrap_or_default().to_string();
            finalize_track(st, &track_id, attempts >= max_attempts).await
        }
        TRANSCODE => transcode(st, &payload).await,
        COMPOSITE => {
            let output_id = payload["outputId"].as_str().unwrap_or_default().to_string();
            composite::make(st, &output_id, attempts >= max_attempts).await
        }
        other => Err(anyhow!("unknown job queue {other}")),
    };
    match result {
        Ok(()) => {
            tracing::info!(job = id, queue, secs = started.elapsed().as_secs(), "job done");
            sqlx::query("UPDATE jobs SET status = 'done', last_error = NULL WHERE id = $1")
                .bind(id)
                .execute(&st.db)
                .await?;
        }
        Err(e) => {
            let message = format!("{e:#}");
            tracing::error!(job = id, queue, attempts, error = %message, "job failed");
            let retry = attempts < max_attempts;
            sqlx::query(
                "UPDATE jobs SET status = $2, last_error = $3,
                        run_at = now() + make_interval(secs => $4), locked_at = NULL
                  WHERE id = $1",
            )
            .bind(id)
            .bind(if retry { "queued" } else { "failed" })
            .bind(message.chars().take(2000).collect::<String>())
            .bind(60.0 * attempts as f64)
            .execute(&st.db)
            .await?;
        }
    }
    Ok(true)
}

// ── Take status ──────────────────────────────────────────────────────────

/// A stopped take is PROCESSING while any track is still being built, then
/// READY (at least one track finished) or FAILED.
async fn settle_session(st: &AppState, session_id: &str) -> Result<()> {
    let counts: Option<(String, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT s.status,
                count(r.id),
                count(r.id) FILTER (WHERE r.status = 'READY'),
                count(r.id) FILTER (WHERE r.status = 'FAILED'),
                count(r.id) FILTER (WHERE r.status IN ('UPLOADED', 'PROCESSING'))
           FROM recording_sessions s LEFT JOIN participant_recordings r ON r.recording_session_id = s.id
          WHERE s.id = $1 GROUP BY s.status",
    )
    .bind(session_id)
    .fetch_optional(&st.db)
    .await?;
    let Some((status, total, ready, failed, building)) = counts else {
        return Ok(());
    };
    if status == "ACTIVE" || total == 0 {
        return Ok(());
    }
    let next = if ready + failed == total {
        if ready > 0 { "READY" } else { "FAILED" }
    } else if building > 0 {
        "PROCESSING"
    } else {
        return Ok(()); // still waiting for uploads
    };
    if next != status {
        sqlx::query("UPDATE recording_sessions SET status = $2 WHERE id = $1 AND status <> 'ACTIVE'")
            .bind(session_id)
            .bind(next)
            .execute(&st.db)
            .await?;
    }
    Ok(())
}

async fn maintenance(st: &AppState) -> Result<()> {
    // A take whose space ended some other way must not stay "recording".
    let orphaned: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT r.space_id FROM recording_sessions r JOIN spaces s ON s.id = r.space_id
          WHERE r.status = 'ACTIVE' AND s.status <> 'LIVE'",
    )
    .fetch_all(&st.db)
    .await?;
    for space_id in orphaned {
        if let Err(e) = crate::recordings::stop_active_for_space(st, &space_id).await {
            tracing::error!(error = ?e, space_id, "stopping orphaned take failed");
        }
    }

    // Tracks whose uploads stalled (a closed tab, a crashed laptop): build
    // them from whatever arrived. A missing chunk costs a glitch, not the take.
    let stalled: Vec<(String, String, Option<i32>)> = sqlx::query_as(
        "SELECT r.id, r.recording_session_id,
                (SELECT max(sequence_number) + 1 FROM recording_segments s WHERE s.participant_recording_id = r.id)
           FROM participant_recordings r JOIN recording_sessions rs ON rs.id = r.recording_session_id
          WHERE NOT r.is_complete AND rs.status <> 'ACTIVE'
            AND rs.stopped_at < now() - make_interval(mins => $1)
            AND COALESCE(r.last_chunk_at, r.created_at) < now() - make_interval(mins => $1)",
    )
    .bind(STALE_UPLOAD_MINUTES)
    .fetch_all(&st.db)
    .await?;
    for (id, session_id, observed) in stalled {
        tracing::warn!(track = id, "uploads stalled; building from the chunks that arrived");
        sqlx::query(
            "UPDATE participant_recordings SET is_complete = TRUE,
                    expected_segments = GREATEST(COALESCE(expected_segments, 0), COALESCE($2, 0)),
                    status = CASE WHEN $2 IS NULL THEN 'FAILED' ELSE 'UPLOADED' END,
                    processing_error = CASE WHEN $2 IS NULL THEN 'No chunks were uploaded' ELSE processing_error END,
                    updated_at = now()
              WHERE id = $1 AND NOT is_complete",
        )
        .bind(&id)
        .bind(observed)
        .execute(&st.db)
        .await?;
        check_session(st, &session_id).await;
    }

    // Takes stopped long ago where nobody's recorder ever registered a track.
    sqlx::query(
        "UPDATE recording_sessions s SET status = 'FAILED'
          WHERE s.status = 'STOPPED' AND s.stopped_at < now() - make_interval(mins => $1)
            AND NOT EXISTS (SELECT 1 FROM participant_recordings r WHERE r.recording_session_id = s.id)",
    )
    .bind(STALE_UPLOAD_MINUTES * 2)
    .execute(&st.db)
    .await?;

    // Finished tracks don't need their chunks after the retention window.
    if let Some(storage) = &st.storage {
        let old: Vec<(String, String)> = sqlx::query_as(
            "SELECT s.id, s.asset_key FROM recording_segments s
               JOIN participant_recordings r ON r.id = s.participant_recording_id
              WHERE r.status = 'READY' AND s.status = 'UPLOADED'
                AND r.updated_at < now() - make_interval(hours => $1)
              LIMIT 500",
        )
        .bind(CHUNK_RETENTION_HOURS)
        .fetch_all(&st.db)
        .await?;
        for (id, key) in old {
            storage.delete(&key).await?;
            sqlx::query("UPDATE recording_segments SET status = 'PROCESSED' WHERE id = $1")
                .bind(&id)
                .execute(&st.db)
                .await?;
        }
    }
    Ok(())
}

// ── Finalize ─────────────────────────────────────────────────────────────

pub struct TempDir(pub PathBuf);

impl TempDir {
    pub async fn new(label: &str) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("casatune-{label}-{}", new_id()));
        tokio::fs::create_dir_all(&path).await?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn storage(st: &AppState) -> Result<Arc<Storage>> {
    st.storage.clone().ok_or_else(|| anyhow!("file storage is not configured"))
}

async fn finalize_track(st: &AppState, track_id: &str, last_attempt: bool) -> Result<()> {
    let Some(track) = sqlx::query_as::<_, Track>(sqlf!("SELECT {TRACK_COLS} FROM participant_recordings WHERE id = $1"))
        .bind(track_id)
        .fetch_optional(&st.db)
        .await?
    else {
        return Ok(()); // deleted meanwhile
    };
    let session = sqlx::query_as::<_, Session>(sqlf!("SELECT {SESSION_COLS} FROM recording_sessions WHERE id = $1"))
        .bind(&track.recording_session_id)
        .fetch_one(&st.db)
        .await?;
    sqlx::query("UPDATE participant_recordings SET status = 'PROCESSING', processing_error = NULL, updated_at = now() WHERE id = $1")
        .bind(track_id)
        .execute(&st.db)
        .await?;
    settle_session(st, &session.id).await?;

    let result = build_track(st, &track, &session).await;
    if let Err(e) = &result {
        if last_attempt {
            let message: String = format!("{e:#}").chars().take(500).collect();
            sqlx::query(
                "UPDATE participant_recordings SET status = 'FAILED', processing_error = $2, updated_at = now() WHERE id = $1",
            )
            .bind(track_id)
            .bind(&message)
            .execute(&st.db)
            .await?;
            if track.container.as_deref() != Some("pcm") {
                upsert_output(st, &track, &session, OutputFile::failed(&message)).await?;
            }
        } else {
            sqlx::query("UPDATE participant_recordings SET status = 'UPLOADED', updated_at = now() WHERE id = $1")
                .bind(track_id)
                .execute(&st.db)
                .await?;
        }
    }
    settle_session(st, &session.id).await?;
    result
}

/// Download a track's chunks in order into "parts": a new part starts when a
/// chunk opens a new container (the recorder restarted).
async fn download_parts(storage: &Storage, segments: &[Chunk], dir: &Path) -> Result<(Vec<RawPart>, usize)> {
    let mut parts = Vec::new();
    let mut current: Option<tokio::fs::File> = None;
    let mut missing = 0;
    for chunk in segments {
        let (seq, key) = (chunk.sequence_number, &chunk.asset_key);
        let Some(head) = storage.head_bytes(key, 8).await? else {
            tracing::warn!(key, seq, "chunk object missing");
            missing += 1;
            continue;
        };
        if current.is_none() || starts_container(&head) {
            if let Some(mut f) = current.take() {
                f.flush().await?;
            }
            let path = dir.join(format!("part-{}.bin", parts.len()));
            current = Some(tokio::fs::File::create(&path).await?);
            parts.push(RawPart { path, start_ms: chunk.start_ms });
        }
        let file = current.as_mut().expect("set above");
        if !storage.append_to(key, file).await? {
            missing += 1;
        }
    }
    if let Some(mut f) = current {
        f.flush().await?;
    }
    Ok((parts, missing))
}

/// WebM/Matroska EBML magic, or an MP4 `ftyp` init segment.
fn starts_container(b: &[u8]) -> bool {
    b.len() >= 8 && (b[..4] == [0x1a, 0x45, 0xdf, 0xa3] || &b[4..8] == b"ftyp")
}

struct OutputFile {
    status: &'static str,
    key: Option<String>,
    thumbnail: Option<String>,
    mime: Option<&'static str>,
    duration_ms: Option<i64>,
    size: Option<i64>,
    width: Option<i32>,
    height: Option<i32>,
    fps: Option<i32>,
    has_video: bool,
    has_audio: bool,
    error: Option<String>,
}

impl OutputFile {
    fn failed(message: &str) -> Self {
        Self {
            status: "FAILED",
            key: None,
            thumbnail: None,
            mime: None,
            duration_ms: None,
            size: None,
            width: None,
            height: None,
            fps: None,
            has_video: false,
            has_audio: false,
            error: Some(message.to_string()),
        }
    }
}

async fn build_track(st: &AppState, track: &Track, session: &Session) -> Result<()> {
    let storage = storage(st)?;
    let segments: Vec<Chunk> = sqlx::query_as(
        "SELECT sequence_number, asset_key, start_ms, size_bytes, sample_rate, bit_depth, channel_count
           FROM recording_segments WHERE participant_recording_id = $1 ORDER BY sequence_number",
    )
    .bind(&track.id)
    .fetch_all(&st.db)
    .await?;
    if segments.is_empty() {
        bail!("No chunks were uploaded");
    }
    let space_id = session.space_id.clone().unwrap_or_default();
    let participant = track.participant_id.clone().unwrap_or_default();
    let base = format!("spaces/{space_id}/sessions/{}/{participant}/{}", session.id, track.id);
    let tmp = TempDir::new(&track.id).await?;

    if track.container.as_deref() == Some("pcm") {
        return build_pcm(st, &storage, track, session, &segments, &base, &tmp.0).await;
    }

    let (parts, missing) = download_parts(&storage, &segments, &tmp.0).await?;
    if parts.is_empty() {
        bail!("None of the uploaded chunks could be read");
    }
    if missing > 0 {
        tracing::warn!(track = track.id, missing, "building from the chunks that are there");
    }
    let mut probes = Vec::new();
    for part in parts {
        match probe(&part.path).await {
            Ok(p) => probes.push((part, p)),
            Err(e) => tracing::warn!(track = track.id, part = %part.path.display(), error = %e, "skipping unreadable part"),
        }
    }
    if probes.is_empty() {
        bail!("The recording could not be read");
    }
    let has_video = probes.iter().any(|(_, p)| p.width.is_some());
    let has_audio = probes.iter().any(|(_, p)| p.has_audio);

    let (pieces, mime, ext) = if has_video {
        (encode_video(&probes, session, has_audio, &tmp.0).await?, "video/mp4", "mp4")
    } else {
        (encode_audio(&probes, &tmp.0).await?, "audio/webm", "webm")
    };
    let layout = locate_pieces(&pieces, track.start_offset_ms.unwrap_or(0), has_video).await?;
    let master = join_pieces(pieces.into_iter().map(|p| p.path).collect(), &tmp.0, ext).await?;
    let info = probe(&master).await?;
    let master_key = format!("{base}/master.{ext}");
    let size = storage.upload_file(&master_key, &master, mime).await? as i64;

    let mut thumbnail_key = None;
    if has_video {
        let thumb = tmp.0.join("thumbnail.jpg");
        let at = (info.duration_ms.unwrap_or(0) as f64 / 2000.0).min(1.0);
        let args = args(&["-y", "-ss", &format!("{at:.2}"), "-i"])
            .chain_path(&master)
            .then(&["-frames:v", "1", "-vf", "scale=640:-2", "-q:v", "4"])
            .chain_path(&thumb);
        if ffmpeg(&args).await.is_ok() {
            let key = format!("{base}/thumbnail.jpg");
            storage.upload_file(&key, &thumb, "image/jpeg").await?;
            thumbnail_key = Some(key);
        }
    }

    sqlx::query(
        "UPDATE participant_recordings SET status = 'READY', merged_file_key = $2, thumbnail_key = $3,
                duration_ms = $4, file_size = $5, mime_type = $6,
                width = COALESCE($7, width), height = COALESCE($8, height), fps = COALESCE($9, fps),
                parts = $10, processing_error = NULL, updated_at = now()
          WHERE id = $1",
    )
    .bind(&track.id)
    .bind(&master_key)
    .bind(&thumbnail_key)
    .bind(info.duration_ms)
    .bind(size)
    .bind(mime)
    .bind(info.width)
    .bind(info.height)
    .bind(info.fps)
    .bind(sqlx::types::Json(&layout))
    .execute(&st.db)
    .await?;
    upsert_output(
        st,
        track,
        session,
        OutputFile {
            status: "READY",
            key: Some(master_key),
            thumbnail: thumbnail_key,
            mime: Some(mime),
            duration_ms: info.duration_ms,
            size: Some(size),
            width: info.width,
            height: info.height,
            fps: info.fps,
            has_video,
            has_audio,
            error: None,
        },
    )
    .await
}

/// Where each piece sits on the take's clock and in the joined file.
async fn locate_pieces(pieces: &[RawPart], track_start_ms: i64, has_video: bool) -> Result<Vec<Part>> {
    let mut at = 0;
    let mut layout = Vec::new();
    for piece in pieces {
        let len = probe(&piece.path).await?.duration_ms.unwrap_or(0);
        layout.push(Part {
            start: track_start_ms + piece.start_ms,
            at,
            len,
            black: has_video && is_black(&piece.path).await?,
        });
        at += len;
    }
    Ok(layout)
}

/// Looks at keyframes only (one every 2 s), so it takes seconds.
async fn is_black(path: &Path) -> Result<bool> {
    let a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-threads", "1", "-skip_frame", "nokey", "-i"]
        .iter()
        .map(|s| s.to_string())
        .chain([path.display().to_string()])
        .chain(
            ["-an", "-vf", "scale=160:-2,signalstats,metadata=print:key=lavfi.signalstats.YMAX:file=-", "-f", "null", "-"]
                .iter()
                .map(|s| s.to_string()),
        )
        .collect();
    let out = run_tool("ffmpeg", &a).await?;
    let mut levels = std::str::from_utf8(&out)?
        .lines()
        .filter_map(|l| l.strip_prefix("lavfi.signalstats.YMAX=")?.trim().parse::<f64>().ok())
        .peekable();
    Ok(levels.peek().is_some() && levels.all(|level| level < BLACK_LEVEL))
}

/// Each part → a CFR H.264/AAC piece at one frame size, ready to be joined.
async fn encode_video(
    parts: &[(RawPart, Probe)],
    session: &Session,
    has_audio: bool,
    dir: &Path,
) -> Result<Vec<RawPart>> {
    // The take's frame size: the first part's, capped to the session's
    // resolution on its short side, even numbers for H.264.
    let first = parts.iter().find(|(_, p)| p.width.is_some()).map(|(_, p)| p).expect("has video");
    let (mut w, mut h) = (first.width.unwrap_or(1280) as f64, first.height.unwrap_or(720) as f64);
    let cap = session.video_resolution.max(360) as f64;
    let short = w.min(h);
    if short > cap {
        w = w * cap / short;
        h = h * cap / short;
    }
    let (w, h) = (((w / 2.0).round() * 2.0) as i64, ((h / 2.0).round() * 2.0) as i64);
    let fps = session.target_fps.max(1);
    let vf = format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1,fps={fps}"
    );
    let mut pieces = Vec::new();
    for (i, (part, p)) in parts.iter().enumerate() {
        if p.width.is_none() {
            continue; // an audio-only fragment can't join a video take
        }
        let out = dir.join(format!("piece-{i}.mp4"));
        let mut a = args(&["-y", "-fflags", "+genpts+igndts", "-err_detect", "ignore_err", "-i"]).chain_path(&part.path);
        let silent = has_audio && !p.has_audio;
        if silent {
            a = a.then(&["-f", "lavfi", "-i", "anullsrc=channel_layout=stereo:sample_rate=48000"]);
        }
        a = a.then(&["-map", "0:v:0"]);
        if has_audio {
            a = a.then(&["-map", if silent { "1:a:0" } else { "0:a:0" }]);
        }
        a = a.then(&["-vf", &vf, "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p",
            "-g", &(fps * 2).to_string()]);
        if has_audio {
            a = a.then(&["-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-ac", "2"]);
            if silent {
                a = a.then(&["-shortest"]);
            }
        } else {
            a = a.then(&["-an"]);
        }
        a = a.then(&["-movflags", "+faststart"]).chain_path(&out);
        ffmpeg(&a).await.with_context(|| format!("encoding part {i}"))?;
        pieces.push(RawPart { path: out, start_ms: part.start_ms });
    }
    Ok(pieces)
}

async fn encode_audio(parts: &[(RawPart, Probe)], dir: &Path) -> Result<Vec<RawPart>> {
    let mut pieces = Vec::new();
    for (i, (part, p)) in parts.iter().enumerate() {
        if !p.has_audio {
            continue;
        }
        let out = dir.join(format!("piece-{i}.webm"));
        let a = args(&["-y", "-fflags", "+genpts+igndts", "-err_detect", "ignore_err", "-i"])
            .chain_path(&part.path)
            .then(&["-vn", "-c:a", "libopus", "-b:a", "160k", "-ar", "48000"])
            .chain_path(&out);
        ffmpeg(&a).await.with_context(|| format!("encoding part {i}"))?;
        pieces.push(RawPart { path: out, start_ms: part.start_ms });
    }
    Ok(pieces)
}

pub async fn join_pieces(mut pieces: Vec<PathBuf>, dir: &Path, ext: &str) -> Result<PathBuf> {
    match pieces.len() {
        0 => bail!("The recording has no usable media"),
        1 => Ok(pieces.remove(0)),
        _ => {
            let list = dir.join("pieces.txt");
            let body: String = pieces
                .iter()
                .map(|p| format!("file '{}'\n", p.display().to_string().replace('\'', "'\\''")))
                .collect();
            tokio::fs::write(&list, body).await?;
            let out = dir.join(format!("joined.{ext}"));
            let mut a = args(&["-y", "-f", "concat", "-safe", "0", "-i"]).chain_path(&list).then(&["-c", "copy"]);
            if ext == "mp4" {
                a = a.then(&["-movflags", "+faststart"]);
            }
            ffmpeg(&a.chain_path(&out)).await.context("joining parts")?;
            Ok(out)
        }
    }
}

/// PCM chunks (start, bytes) → the stretches that run on without a break.
fn pcm_parts(chunks: &[(i64, i64)], bytes_per_second: i64, track_start_ms: i64) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let (mut total, mut part_bytes) = (0, 0);
    for (start_ms, bytes) in chunks {
        let start = track_start_ms + start_ms;
        match parts.last_mut() {
            Some(p) if (start - (p.start + p.len)).abs() <= PCM_BREAK_MS => {
                part_bytes += bytes;
                p.len = part_bytes * 1000 / bytes_per_second;
            }
            _ => {
                part_bytes = *bytes;
                parts.push(Part {
                    start,
                    at: total * 1000 / bytes_per_second,
                    len: bytes * 1000 / bytes_per_second,
                    black: false,
                });
            }
        }
        total += bytes;
    }
    parts
}

/// Lossless mic audio: raw 24-bit PCM chunks → one WAV, attached to the
/// person's video (or offered on its own when there is none).
async fn build_pcm(
    st: &AppState,
    storage: &Storage,
    track: &Track,
    session: &Session,
    segments: &[Chunk],
    base: &str,
    dir: &Path,
) -> Result<()> {
    let first = &segments[0];
    let rate = first.sample_rate.or(track.sample_rate).unwrap_or(48000);
    let bits = first.bit_depth.unwrap_or(24);
    let channels = first.channel_count.or(track.channels).unwrap_or(1);
    let format = match bits {
        16 => "s16le",
        32 => "s32le",
        _ => "s24le",
    };
    let raw = dir.join("audio.pcm");
    let mut file = tokio::fs::File::create(&raw).await?;
    let mut present = Vec::new();
    for chunk in segments {
        if storage.append_to(&chunk.asset_key, &mut file).await? {
            present.push((chunk.start_ms, chunk.size_bytes));
        } else {
            tracing::warn!(track = track.id, seq = chunk.sequence_number, "PCM chunk missing");
        }
    }
    let bytes_per_second = (rate as i64 * channels as i64 * bits as i64 / 8).max(1);
    let layout = pcm_parts(&present, bytes_per_second, track.start_offset_ms.unwrap_or(0));
    file.flush().await?;
    drop(file);
    let wav = dir.join("audio.wav");
    let a = args(&["-y", "-f", format, "-ar", &rate.to_string(), "-ac", &channels.to_string(), "-i"])
        .chain_path(&raw)
        .then(&["-c:a", if bits == 16 { "pcm_s16le" } else { "pcm_s24le" }])
        .chain_path(&wav);
    ffmpeg(&a).await.context("writing WAV")?;
    let info = probe(&wav).await?;
    let key = format!("{base}/audio.wav");
    let size = storage.upload_file(&key, &wav, "audio/wav").await? as i64;
    sqlx::query(
        "UPDATE participant_recordings SET status = 'READY', merged_file_key = $2, duration_ms = $3,
                file_size = $4, mime_type = 'audio/wav', parts = $5, processing_error = NULL, updated_at = now()
          WHERE id = $1",
    )
    .bind(&track.id)
    .bind(&key)
    .bind(info.duration_ms)
    .bind(size)
    .bind(sqlx::types::Json(&layout))
    .execute(&st.db)
    .await?;

    let participant = track.participant_id.clone().unwrap_or_default();
    let linked = sqlx::query(
        "UPDATE final_outputs SET audio_wav_key = $3, updated_at = now()
          WHERE recording_session_id = $1 AND target_participant_id = $2 AND variant = 'RAW'
            AND source_recording_id IN (SELECT id FROM participant_recordings
                  WHERE recording_session_id = $1 AND participant_id = $2
                    AND NOT is_screen_share AND COALESCE(container, '') <> 'pcm')",
    )
    .bind(&session.id)
    .bind(&participant)
    .bind(&key)
    .execute(&st.db)
    .await?
    .rows_affected();
    let has_main_track: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM participant_recordings
          WHERE recording_session_id = $1 AND participant_id = $2
            AND NOT is_screen_share AND COALESCE(container, '') <> 'pcm' AND status <> 'FAILED')",
    )
    .bind(&session.id)
    .bind(&participant)
    .fetch_one(&st.db)
    .await?;
    // No camera/mic file to attach to (or it failed): the WAV is the download.
    if linked == 0 && !has_main_track {
        upsert_output(
            st,
            track,
            session,
            OutputFile {
                status: "READY",
                key: Some(key),
                thumbnail: None,
                mime: Some("audio/wav"),
                duration_ms: info.duration_ms,
                size: Some(size),
                width: None,
                height: None,
                fps: None,
                has_video: false,
                has_audio: true,
                error: None,
            },
        )
        .await?;
    }
    Ok(())
}

/// One downloadable file per track (`final_outputs`, PER_PARTICIPANT / RAW).
async fn upsert_output(st: &AppState, track: &Track, session: &Session, f: OutputFile) -> Result<()> {
    let mode = match (f.has_video, f.has_audio) {
        (true, true) => "MIXED",
        (true, false) => "VIDEO_ONLY",
        _ => "AUDIO_ONLY",
    };
    // The person's lossless WAV, if it finished first.
    let wav: Option<String> = if f.mime == Some("audio/wav") {
        f.key.clone()
    } else if track.is_screen_share {
        None
    } else {
        sqlx::query_scalar(
            "SELECT merged_file_key FROM participant_recordings
              WHERE recording_session_id = $1 AND participant_id = $2 AND container = 'pcm'
                AND status = 'READY' AND merged_file_key IS NOT NULL
              ORDER BY created_at DESC LIMIT 1",
        )
        .bind(&session.id)
        .bind(&track.participant_id)
        .fetch_optional(&st.db)
        .await?
    };
    let existing: Option<String> =
        sqlx::query_scalar("SELECT id FROM final_outputs WHERE source_recording_id = $1 AND variant = 'RAW' LIMIT 1")
            .bind(&track.id)
            .fetch_optional(&st.db)
            .await?;
    let id = existing.unwrap_or_else(new_id);
    sqlx::query(
        "INSERT INTO final_outputs
           (id, recording_session_id, space_id, type, mode, variant, target_participant_id,
            source_recording_id, width, height, fps, has_audio, has_video, video_label, audio_label,
            thumbnail_key, master_key, audio_wav_key, mime_type, duration_ms, file_size, status, error_message)
         VALUES ($1,$2,$3,'PER_PARTICIPANT',$4,'RAW',$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21)
         ON CONFLICT (id) DO UPDATE SET
            mode = EXCLUDED.mode, width = EXCLUDED.width, height = EXCLUDED.height, fps = EXCLUDED.fps,
            has_audio = EXCLUDED.has_audio, has_video = EXCLUDED.has_video,
            thumbnail_key = EXCLUDED.thumbnail_key, master_key = EXCLUDED.master_key,
            audio_wav_key = COALESCE(EXCLUDED.audio_wav_key, final_outputs.audio_wav_key),
            mime_type = EXCLUDED.mime_type, duration_ms = EXCLUDED.duration_ms,
            file_size = EXCLUDED.file_size, status = EXCLUDED.status,
            error_message = EXCLUDED.error_message, updated_at = now()",
    )
    .bind(&id)
    .bind(&session.id)
    .bind(&session.space_id)
    .bind(mode)
    .bind(&track.participant_id)
    .bind(&track.id)
    .bind(f.width)
    .bind(f.height)
    .bind(f.fps)
    .bind(f.has_audio)
    .bind(f.has_video)
    .bind(&track.video_label)
    .bind(&track.audio_label)
    .bind(&f.thumbnail)
    .bind(&f.key)
    .bind(&wav)
    .bind(f.mime)
    .bind(f.duration_ms)
    .bind(f.size)
    .bind(f.status)
    .bind(&f.error)
    .execute(&st.db)
    .await?;
    Ok(())
}

// ── Transcode ────────────────────────────────────────────────────────────

async fn transcode(st: &AppState, payload: &Value) -> Result<()> {
    let storage = storage(st)?;
    let (Some(source), Some(target), Some(format)) = (
        payload["source"].as_str(),
        payload["target"].as_str(),
        payload["format"].as_str(),
    ) else {
        bail!("bad transcode payload");
    };
    if storage.exists(target).await? {
        return Ok(());
    }
    let tmp = TempDir::new("transcode").await?;
    let ext = source.rsplit('.').next().unwrap_or("bin");
    let input = tmp.0.join(format!("input.{ext}"));
    if !storage.download_to(source, &input).await? {
        bail!("source file {source} is gone");
    }
    let output = tmp.0.join(format!("output.{format}"));
    let mut a = args(&["-y", "-i"]).chain_path(&input);
    let mime = match format {
        "mp3" => {
            a = a.then(&["-vn", "-c:a", "libmp3lame", "-q:a", "2"]);
            "audio/mpeg"
        }
        "wav" => {
            a = a.then(&["-vn", "-c:a", "pcm_s16le"]);
            "audio/wav"
        }
        "mp4" => {
            a = a.then(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
                "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
            "video/mp4"
        }
        other => bail!("unsupported format {other}"),
    };
    ffmpeg(&a.chain_path(&output)).await?;
    storage.upload_file(target, &output, mime).await?;
    Ok(())
}

// ── ffmpeg ───────────────────────────────────────────────────────────────

pub struct Args(Vec<String>);

pub fn args(a: &[&str]) -> Args {
    Args(a.iter().map(|s| s.to_string()).collect())
}

impl Args {
    pub fn then(mut self, a: &[&str]) -> Self {
        self.0.extend(a.iter().map(|s| s.to_string()));
        self
    }
    pub fn chain_path(mut self, p: &Path) -> Self {
        self.0.push(p.display().to_string());
        self
    }
}

fn threads() -> String {
    std::env::var("FFMPEG_THREADS").ok().filter(|v| v.parse::<u32>().is_ok()).unwrap_or_else(|| "2".into())
}

/// Run a media tool at low priority so the other apps on the box stay snappy.
async fn run_tool(tool: &str, a: &[String]) -> Result<Vec<u8>> {
    let mut cmd = if cfg!(unix) {
        let mut c = Command::new("nice");
        c.args(["-n", "10", tool]);
        c
    } else {
        Command::new(tool)
    };
    let out = cmd
        .args(a)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .with_context(|| format!("starting {tool}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: String = err.lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" | ");
        bail!("{tool} failed ({}): {tail}", out.status);
    }
    Ok(out.stdout)
}

pub async fn ffmpeg(a: &Args) -> Result<()> {
    let mut full = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-nostdin".into(),
        "-threads".into(), threads()];
    // Encoder threads go after the inputs; a global -threads covers decoding.
    full.extend(a.0.iter().cloned());
    let n = full.len();
    full.insert(n - 1, threads());
    full.insert(n - 1, "-threads".into());
    run_tool("ffmpeg", &full).await.map(|_| ())
}

#[derive(Debug, Default)]
pub struct Probe {
    pub duration_ms: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub fps: Option<i32>,
    pub has_audio: bool,
}

pub async fn probe(path: &Path) -> Result<Probe> {
    let out = run_tool(
        "ffprobe",
        &[
            "-v".into(), "error".into(),
            "-show_entries".into(), "stream=codec_type,width,height,avg_frame_rate:format=duration".into(),
            "-of".into(), "json".into(),
            path.display().to_string(),
        ],
    )
    .await?;
    let v: Value = serde_json::from_slice(&out)?;
    let mut p = Probe {
        duration_ms: v["format"]["duration"].as_str().and_then(|d| d.parse::<f64>().ok()).map(|d| (d * 1000.0).round() as i64),
        ..Default::default()
    };
    for s in v["streams"].as_array().into_iter().flatten() {
        match s["codec_type"].as_str() {
            Some("video") if p.width.is_none() => {
                p.width = s["width"].as_i64().map(|n| n as i32);
                p.height = s["height"].as_i64().map(|n| n as i32);
                p.fps = s["avg_frame_rate"].as_str().and_then(|r| {
                    let (a, b) = r.split_once('/')?;
                    let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
                    (b > 0.0 && a > 0.0).then(|| (a / b).round() as i32)
                });
            }
            Some("audio") => p.has_audio = true,
            _ => {}
        }
    }
    if p.width.is_none() && !p.has_audio {
        bail!("no audio or video stream");
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_breaks_start_a_new_part() {
        // 1000 bytes/s. Drift of a few ms stays in one part; a 5 s hole doesn't.
        let parts = pcm_parts(&[(0, 1000), (1004, 1000), (7000, 500)], 1000, 250);
        let shape: Vec<_> = parts.iter().map(|p| (p.start, p.at, p.len)).collect();
        assert_eq!(shape, [(250, 0, 2000), (7250, 2000, 500)]);
    }

    #[test]
    fn detects_container_starts() {
        assert!(starts_container(&[0x1a, 0x45, 0xdf, 0xa3, 0, 0, 0, 0]));
        assert!(starts_container(b"\0\0\0\x18ftypmp42"));
        assert!(!starts_container(&[0x1f, 0x43, 0xb6, 0x75, 1, 2, 3, 4])); // a WebM cluster
        assert!(!starts_container(b"short"));
    }
}
