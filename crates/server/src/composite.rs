//! Everyone in one video: a take's finished tracks laid out together on its
//! recorded time, with all the sound mixed. Made on request.
//!
//! The picture is cut into scenes: stretches where the same people are on
//! screen. Each is rendered in pieces of up to half a minute and the pieces are
//! joined, so a long take shows progress and steps aside for other work.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{
    recordings::{SESSION_COLS, Session},
    state::{AppState, new_id},
    worker::{TempDir, args, ffmpeg, join_pieces, probe, storage},
};

/// A stretch of a finished track: `len` ms that begin at `start` on the take's
/// clock and at `at` in the file.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub start: i64,
    pub at: i64,
    pub len: i64,
    /// The camera was off: nothing but black.
    #[serde(default)]
    pub black: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    /// Name tags on the picture.
    pub show_names: bool,
    /// People whose camera is off get a tile with their name.
    pub show_camera_off: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { show_names: true, show_camera_off: false }
    }
}

/// Recorders start, stop and swap tracks a little apart. Gaps up to this long
/// are covered by a still frame instead of someone leaving and coming back.
const HOLD_MS: i64 = 2000;
const PIECE_SECS: i64 = 30;
const NAME_CHARS: usize = 28;
const BACKGROUND: &str = "0x0a0a0b";
const CAMERA_OFF: &str = "0x1b2333";
/// From the fonts-dejavu-core package (see the Dockerfile).
const FONT: &str =
    if cfg!(windows) { "C:/Windows/Fonts/arial.ttf" } else { "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf" };

// ── Timeline ─────────────────────────────────────────────────────────────

struct Source {
    name: String,
    screen: bool,
    width: i64,
    height: i64,
    parts: Vec<Part>,
}

/// A stretch of one source's footage (`from..to` on the take's clock) and how
/// long it keeps its place in the picture.
#[derive(Debug, PartialEq)]
struct Clip {
    source: usize,
    from: i64,
    to: i64,
    /// Where `from` is in the file.
    at: i64,
    hold_from: i64,
    hold_to: i64,
    black: bool,
}

/// The take's first and last footage.
fn span(sources: &[Source]) -> Option<(i64, i64)> {
    let parts = || sources.iter().flat_map(|s| &s.parts).filter(|p| p.len > 0);
    Some((parts().map(|p| p.start).min()?, parts().map(|p| p.start + p.len).max()?))
}

fn clips_of(index: usize, source: &Source, (begin, end): (i64, i64)) -> Vec<Clip> {
    let mut parts: Vec<Part> = source.parts.iter().filter(|p| p.len > 0).copied().collect();
    parts.sort_by_key(|p| p.start);
    let mut clips: Vec<Clip> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        // A new recorder starts just before the old one stops: the new one wins.
        let next = parts.get(i + 1).map(|n| n.start);
        let to = next.map_or(p.start + p.len, |n| n.min(p.start + p.len));
        if to <= p.start {
            continue;
        }
        let until = next.unwrap_or(end);
        clips.push(Clip {
            source: index,
            from: p.start,
            to,
            at: p.at,
            hold_from: if i == 0 && p.start - begin <= HOLD_MS { begin } else { p.start },
            hold_to: if until - to <= HOLD_MS { until } else { to },
            black: p.black,
        });
    }
    clips
}

/// Frames `from..to` with the same clips on screen.
#[derive(Debug, PartialEq)]
struct Scene {
    from: i64,
    to: i64,
    clips: Vec<usize>,
}

fn scenes(sources: &[Source], clips: &[Clip], options: Options, span: (i64, i64), fps: i64) -> Vec<Scene> {
    let frame = |ms: i64| ((ms - span.0) * fps + 500) / 1000;
    let mut cuts: Vec<i64> = clips
        .iter()
        .flat_map(|c| [frame(c.hold_from), frame(c.hold_to)])
        .chain([0, frame(span.1)])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut scenes: Vec<Scene> = Vec::new();
    for pair in cuts.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let here: Vec<usize> = (0..clips.len())
            .filter(|&i| frame(clips[i].hold_from) <= from && frame(clips[i].hold_to) >= to)
            .collect();
        let mut shown: Vec<usize> =
            here.iter().copied().filter(|&i| options.show_camera_off || !clips[i].black).collect();
        // Every camera is off: names beat an empty picture.
        if shown.is_empty() {
            shown = here;
        }
        shown.sort_by_key(|&i| (!sources[clips[i].source].screen, clips[i].source));
        match scenes.last_mut() {
            Some(last) if last.clips == shown => last.to = to,
            _ => scenes.push(Scene { from, to, clips: shown }),
        }
    }
    scenes
}

// ── Layout ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

fn even(v: f64) -> i64 {
    (v / 2.0).round() as i64 * 2
}

/// The livestream's look (StreamLayout.tsx): a grid, or the first screen big
/// with everyone else in a strip under it.
fn arrange(tiles: usize, screen: bool, width: i64, height: i64) -> Vec<Rect> {
    let full = Rect { x: 0, y: 0, w: width, h: height };
    if tiles <= 1 {
        return vec![full; tiles];
    }
    let pad = even(height as f64 * 0.016);
    let (inner_w, inner_h) = (width - 2 * pad, height - 2 * pad);
    if screen {
        let n = tiles as i64 - 1;
        let strip_h = even(inner_h as f64 * 0.21);
        let w = even((strip_h as f64 * 16.0 / 9.0).min((inner_w - (n - 1) * pad) as f64 / n as f64 - 1.0));
        let left = even((width - n * w - (n - 1) * pad) as f64 / 2.0);
        let main = Rect { x: pad, y: pad, w: inner_w, h: inner_h - strip_h - pad };
        return std::iter::once(main)
            .chain((0..n).map(|i| Rect { x: left + i * (w + pad), y: height - pad - strip_h, w, h: strip_h }))
            .collect();
    }
    let cols = (tiles as f64).sqrt().ceil() as i64;
    let rows = (tiles as i64 + cols - 1) / cols;
    // Rounded down to even, so nothing hangs over the edge.
    let w = (inner_w - (cols - 1) * pad) / cols / 2 * 2;
    let h = (inner_h - (rows - 1) * pad) / rows / 2 * 2;
    (0..tiles as i64)
        .map(|i| {
            let (row, col) = (i / cols, i % cols);
            let in_row = cols.min(tiles as i64 - row * cols);
            let left = even((width - in_row * w - (in_row - 1) * pad) as f64 / 2.0);
            Rect { x: left + col * (w + pad), y: pad + row * (h + pad), w, h }
        })
        .collect()
}

/// Cameras fill their tile unless that would cut most of the picture away (a
/// phone held upright in a wide tile). Screens are always shown whole.
fn fills(source: &Source, r: Rect) -> bool {
    let (picture, tile) = (source.width as f64 / source.height as f64, r.w as f64 / r.h as f64);
    !source.screen && (picture / tile).min(tile / picture) >= 0.45
}

fn label(source: &Source) -> String {
    let mut name: String = source.name.chars().take(NAME_CHARS).collect();
    if source.name.chars().count() > NAME_CHARS {
        name = format!("{}…", name.trim_end());
    }
    if source.screen { format!("{name}'s screen") } else { name }
}

// ── Rendering ────────────────────────────────────────────────────────────

struct Canvas {
    width: i64,
    height: i64,
    fps: i64,
}

/// What every piece of one video shares.
struct Picture<'a> {
    sources: &'a [Source],
    clips: &'a [Clip],
    /// The take's first footage, on its clock.
    begin: i64,
    options: Options,
    canvas: Canvas,
    dir: &'a Path,
}

fn secs(ms: i64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

/// A path inside a filter option.
fn filter_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/").replace(':', "\\\\:")
}

impl Picture<'_> {
    /// Render frames `from..to`, which lie inside `scene`.
    async fn render(&self, scene: &Scene, from: i64, to: i64, out: &Path) -> Result<()> {
        let Canvas { width, height, fps } = self.canvas;
        let frames = to - from;
        let start_ms = self.begin + from * 1000 / fps;
        let length_ms = frames * 1000 / fps + 1;
        let screen = scene.clips.first().is_some_and(|&c| self.sources[self.clips[c].source].screen);
        let rects = arrange(scene.clips.len(), screen, width, height);

        let mut a = args(&["-y", "-filter_complex_threads", "2"]);
        let mut graph = format!("color=c={BACKGROUND}:s={width}x{height}:r={fps},format=yuv420p[base]");
        let mut under = String::from("base");
        let mut texts = Vec::new();
        let font = filter_path(Path::new(FONT));
        let mut inputs = 0;
        for (&c, r) in scene.clips.iter().zip(&rects) {
            let clip = &self.clips[c];
            let source = &self.sources[clip.source];
            let text = filter_path(&self.dir.join(format!("name-{}.txt", clip.source)));
            let size = even((r.h.min(r.w) as f64 * if clip.black { 0.09 } else { 0.042 }).clamp(16.0, 64.0));
            let text = format!("drawtext=textfile={text}:expansion=none:fontfile={font}:fontsize={size}:fontcolor=white");
            if clip.black {
                graph += &format!(
                    ";[{under}]drawbox=x={}:y={}:w={}:h={}:color={CAMERA_OFF}:t=fill[v{c}]",
                    r.x, r.y, r.w, r.h
                );
                texts.push(format!("{text}:x={}+({}-text_w)/2:y={}+({}-text_h)/2", r.x, r.w, r.y, r.h));
            } else {
                // Footage for this piece, with a still frame before or after
                // it where it only holds its place.
                let frame_ms = 1000 / fps + 1;
                let lead = (clip.from - start_ms).max(0);
                let skip = (start_ms - clip.from).clamp(0, (clip.to - clip.from - 2 * frame_ms).max(0));
                let take = (clip.to - clip.from - skip).min(length_ms + frame_ms).max(1);
                a = a
                    .then(&["-threads", "1", "-ss", &secs(clip.at + skip), "-t", &secs(take), "-i"])
                    .chain_path(&self.dir.join(format!("source-{}", clip.source)));
                let fit = if fills(source, *r) {
                    format!("scale={0}:{1}:force_original_aspect_ratio=increase,crop={0}:{1}", r.w, r.h)
                } else {
                    format!(
                        "scale={0}:{1}:force_original_aspect_ratio=decrease:force_divisible_by=2,\
                         pad={0}:{1}:(ow-iw)/2:(oh-ih)/2:color=black",
                        r.w, r.h
                    )
                };
                let lead =
                    if lead > 0 { format!("start_mode=clone:start_duration={}:", secs(lead)) } else { String::new() };
                // start_time: a camera's first frame comes a little after its
                // sound, and that has to stay.
                graph += &format!(
                    ";[{inputs}:v:0]fps={fps}:start_time=0,{fit},setsar=1,format=yuv420p,\
                     tpad={lead}stop_mode=clone:stop=-1[t{c}];[{under}][t{c}]overlay={}:{}[v{c}]",
                    r.x, r.y
                );
                inputs += 1;
                if self.options.show_names {
                    let gap = even(size as f64 * 0.9);
                    texts.push(format!(
                        "{text}:box=1:boxcolor=black@0.6:boxborderw={}:x={}:y={}-text_h",
                        size * 2 / 5,
                        r.x + gap,
                        r.y + r.h - gap
                    ));
                }
            }
            under = format!("v{c}");
        }
        texts.push("format=yuv420p".into());
        graph += &format!(";[{under}]{}[out]", texts.join(","));
        let a = a
            .then(&["-filter_complex", &graph, "-map", "[out]", "-frames:v", &frames.to_string(), "-an"])
            .then(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p"])
            .then(&["-g", &(fps * 2).to_string(), "-video_track_timescale", "90000"])
            .chain_path(out);
        ffmpeg(&a).await
    }
}

/// Everyone's sound on one timeline `total_ms` long.
async fn mix_audio(clips: &[Clip], begin: i64, total_ms: i64, lossless: bool, dir: &Path, out: &Path) -> Result<()> {
    let mut a = args(&["-y"]);
    let mut graph = String::new();
    let mut labels = String::new();
    // Microphones are mono: a lossless mix of them stays mono.
    let channels = if lossless { "mono" } else { "stereo" };
    for (i, clip) in clips.iter().enumerate() {
        a = a
            .then(&["-ss", &secs(clip.at), "-t", &secs(clip.to - clip.from), "-vn", "-i"])
            .chain_path(&dir.join(format!("source-{}", clip.source)));
        graph += &format!(
            "[{i}:a:0]aresample=48000:async=1000:first_pts=0,aformat=sample_fmts=fltp:channel_layouts={channels},\
             adelay={}:all=1[a{i}];",
            clip.from - begin
        );
        labels += &format!("[a{i}]");
    }
    graph += &format!(
        "{labels}amix=inputs={}:normalize=0:duration=longest:dropout_transition=0,\
         alimiter=limit=0.95:level=disabled,apad[out]",
        clips.len()
    );
    a = a.then(&["-filter_complex", &graph, "-map", "[out]", "-t", &secs(total_ms)]);
    a = if lossless {
        a.then(&["-c:a", "pcm_s24le"])
    } else {
        a.then(&["-c:a", "aac", "-b:a", "192k", "-ar", "48000"])
    };
    ffmpeg(&a.chain_path(out)).await
}

// ── The job ──────────────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
struct TrackRow {
    participant_id: Option<String>,
    name: Option<String>,
    is_screen_share: bool,
    container: Option<String>,
    merged_file_key: String,
    width: Option<i32>,
    height: Option<i32>,
    start_offset_ms: Option<i64>,
    duration_ms: Option<i64>,
    parts: Option<sqlx::types::Json<Vec<Part>>>,
    has_video: bool,
    has_audio: bool,
}

/// The finished tracks to combine: every camera and screen, and the lossless
/// microphone of anyone without sound on their camera track.
async fn load_tracks(st: &AppState, session_id: &str) -> Result<Vec<TrackRow>> {
    let mut tracks = sqlx::query_as::<_, TrackRow>(
        "SELECT r.participant_id, COALESCE(p.display_name, u.name) AS name, r.is_screen_share, r.container,
                r.merged_file_key, r.width, r.height, r.start_offset_ms, r.duration_ms, r.parts,
                r.container IS DISTINCT FROM 'pcm' AND COALESCE(o.has_video, r.has_video) AS has_video,
                COALESCE(r.container = 'pcm', FALSE) OR COALESCE(o.has_audio, r.has_audio) AS has_audio
           FROM participant_recordings r
           LEFT JOIN space_participants p ON p.id = r.participant_id
           LEFT JOIN users u ON u.id = p.user_id
           LEFT JOIN final_outputs o ON o.source_recording_id = r.id AND o.variant = 'RAW'
          WHERE r.recording_session_id = $1 AND r.status = 'READY' AND r.merged_file_key IS NOT NULL
          ORDER BY r.created_at, r.id",
    )
    .bind(session_id)
    .fetch_all(&st.db)
    .await?;
    let is_pcm = |t: &TrackRow| t.container.as_deref() == Some("pcm");
    let heard: Vec<Option<String>> = tracks
        .iter()
        .filter(|t| !is_pcm(t) && !t.is_screen_share && t.has_audio)
        .map(|t| t.participant_id.clone())
        .collect();
    tracks.retain(|t| !is_pcm(t) || !heard.contains(&t.participant_id));
    Ok(tracks)
}

/// Whether there's more than one thing to put together.
pub async fn can_combine(st: &AppState, session_id: &str) -> Result<bool> {
    Ok(load_tracks(st, session_id).await?.len() > 1)
}

/// Report progress. False when the recording was deleted meanwhile.
async fn progress(st: &AppState, output_id: &str, percent: i64) -> Result<bool> {
    let rows = sqlx::query(
        "UPDATE final_outputs SET progress = $2, updated_at = now(),
                status = CASE WHEN status = 'READY' THEN status ELSE 'PROCESSING' END
          WHERE id = $1",
    )
    .bind(output_id)
    .bind(percent.clamp(0, 99) as i32)
    .execute(&st.db)
    .await?
    .rows_affected();
    Ok(rows == 1)
}

/// Livestreams need the processor now, and fresh recordings are waited for.
async fn step_aside(st: &AppState) -> Result<()> {
    loop {
        let busy: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM live_streams WHERE status IN ('STARTING', 'LIVE', 'ENDING'))
                 OR EXISTS (SELECT 1 FROM jobs WHERE queue <> 'composite'
                             AND (status = 'running' OR (status = 'queued' AND run_at <= now())))",
        )
        .fetch_one(&st.db)
        .await?;
        if !busy {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}

pub async fn make(st: &AppState, output_id: &str, last_attempt: bool) -> Result<()> {
    let result = build(st, output_id).await;
    if let Err(e) = &result
        && last_attempt
    {
        // An earlier video stays available when making a new one fails.
        sqlx::query(
            "UPDATE final_outputs SET progress = NULL, error_message = $2, updated_at = now(),
                    status = CASE WHEN master_key IS NULL THEN 'FAILED' ELSE 'READY' END
              WHERE id = $1",
        )
        .bind(output_id)
        .bind(format!("{e:#}").chars().take(500).collect::<String>())
        .execute(&st.db)
        .await?;
    }
    result
}

async fn build(st: &AppState, output_id: &str) -> Result<()> {
    type Row = (String, Option<sqlx::types::Json<Options>>, Option<String>);
    let Some((session_id, options, old_key)) =
        sqlx::query_as::<_, Row>("SELECT recording_session_id, options, master_key FROM final_outputs WHERE id = $1")
            .bind(output_id)
            .fetch_optional(&st.db)
            .await?
    else {
        return Ok(()); // deleted meanwhile
    };
    let options = options.map(|o| o.0).unwrap_or_default();
    let session = sqlx::query_as::<_, Session>(sqlf!("SELECT {SESSION_COLS} FROM recording_sessions WHERE id = $1"))
        .bind(&session_id)
        .fetch_one(&st.db)
        .await?;
    let tracks = load_tracks(st, &session_id).await?;
    let sources: Vec<Source> = tracks
        .iter()
        .map(|t| Source {
            name: t.name.clone().unwrap_or_else(|| "Guest".into()),
            screen: t.is_screen_share,
            width: t.width.unwrap_or(1280).max(1) as i64,
            height: t.height.unwrap_or(720).max(1) as i64,
            parts: t.parts.as_ref().map(|p| p.0.clone()).unwrap_or_else(|| {
                let len = t.duration_ms.unwrap_or(0);
                vec![Part { start: t.start_offset_ms.unwrap_or(0), at: 0, len, black: false }]
            }),
        })
        .collect();
    let Some(span) = span(&sources) else { bail!("This recording has nothing to combine") };
    let clips = |wanted: fn(&TrackRow) -> bool| -> Vec<Clip> {
        let wanted = sources.iter().enumerate().filter(|(i, _)| wanted(&tracks[*i]));
        wanted.flat_map(|(i, s)| clips_of(i, s, span)).collect()
    };
    let pictures = clips(|t| t.has_video);
    let sounds = clips(|t| t.has_audio);
    let audio_only = pictures.is_empty();

    let full_hd = session.video_resolution >= 1080;
    let canvas = Canvas {
        width: if full_hd { 1920 } else { 1280 },
        height: if full_hd { 1080 } else { 720 },
        fps: session.target_fps.clamp(15, 30) as i64,
    };
    let fps = canvas.fps;
    let scenes = scenes(&sources, &pictures, options, span, fps);
    let total_frames = scenes.last().map_or(0, |s| s.to);
    let total_ms = if audio_only { span.1 - span.0 } else { total_frames * 1000 / fps };
    if total_ms <= 0 {
        bail!("This recording is empty");
    }

    step_aside(st).await?;
    if !progress(st, output_id, 0).await? {
        return Ok(());
    }
    let storage = storage(st)?;
    let tmp = TempDir::new("composite").await?;
    let dir = &tmp.0;
    for (i, t) in tracks.iter().enumerate() {
        if !storage.download_to(&t.merged_file_key, &dir.join(format!("source-{i}"))).await? {
            bail!("The file of one of the tracks is gone");
        }
        tokio::fs::write(dir.join(format!("name-{i}.txt")), label(&sources[i])).await?;
    }

    let audio = dir.join(if audio_only { "mix.wav" } else { "mix.m4a" });
    if !sounds.is_empty() {
        mix_audio(&sounds, span.0, total_ms, audio_only, dir, &audio).await.context("mixing the sound")?;
    }

    let (file, ext, mime) = if audio_only {
        (audio, "wav", "audio/wav")
    } else {
        let picture = Picture { sources: &sources, clips: &pictures, begin: span.0, options, canvas, dir };
        let mut pieces = Vec::new();
        for scene in &scenes {
            let mut from = scene.from;
            while from < scene.to {
                let to = (from + PIECE_SECS * fps).min(scene.to);
                step_aside(st).await?;
                if !progress(st, output_id, 3 + from * 95 / total_frames).await? {
                    return Ok(());
                }
                let piece = dir.join(format!("piece-{}.mp4", pieces.len()));
                picture
                    .render(scene, from, to, &piece)
                    .await
                    .with_context(|| format!("rendering from frame {from}"))?;
                pieces.push(piece);
                from = to;
            }
        }
        let silent = join_pieces(pieces, dir, "mp4").await?;
        if sounds.is_empty() {
            (silent, "mp4", "video/mp4")
        } else {
            let out = dir.join("combined.mp4");
            let a = args(&["-y", "-i"])
                .chain_path(&silent)
                .then(&["-i"])
                .chain_path(&audio)
                .then(&["-map", "0:v:0", "-map", "1:a:0", "-c", "copy", "-movflags", "+faststart"])
                .chain_path(&out);
            ffmpeg(&a).await.context("adding the sound")?;
            (out, "mp4", "video/mp4")
        }
    };
    if !progress(st, output_id, 98).await? {
        return Ok(());
    }

    let info = probe(&file).await?;
    let space_id = session.space_id.clone().unwrap_or_default();
    // A new name each time, so making it again never serves a half-old file.
    let stem = format!("spaces/{space_id}/sessions/{session_id}/composite/{}", new_id());
    let key = format!("{stem}.{ext}");
    let size = storage.upload_file(&key, &file, mime).await? as i64;
    let mut thumbnail = None;
    if !audio_only {
        let image = dir.join("thumbnail.jpg");
        let a = args(&["-y", "-ss", &secs((total_ms / 2).min(5000)), "-i"])
            .chain_path(&file)
            .then(&["-frames:v", "1", "-vf", "scale=640:-2", "-q:v", "4"])
            .chain_path(&image);
        if ffmpeg(&a).await.is_ok() {
            let key = format!("{stem}.jpg");
            storage.upload_file(&key, &image, "image/jpeg").await?;
            thumbnail = Some(key);
        }
    }
    let saved = sqlx::query(
        "UPDATE final_outputs SET status = 'READY', progress = NULL, error_message = NULL, mode = $2,
                master_key = $3, thumbnail_key = $4, mime_type = $5, duration_ms = $6, file_size = $7,
                width = $8, height = $9, fps = $10, has_video = $11, has_audio = $12, updated_at = now()
          WHERE id = $1",
    )
    .bind(output_id)
    .bind(if audio_only {
        "AUDIO_ONLY"
    } else if sounds.is_empty() {
        "VIDEO_ONLY"
    } else {
        "MIXED"
    })
    .bind(&key)
    .bind(&thumbnail)
    .bind(mime)
    .bind(info.duration_ms)
    .bind(size)
    .bind(info.width)
    .bind(info.height)
    .bind(info.fps)
    .bind(!audio_only)
    .bind(!sounds.is_empty())
    .execute(&st.db)
    .await?
    .rows_affected();
    // The earlier video and formats made from it, or this one if the recording
    // was deleted while it uploaded.
    let unused = if saved == 0 { Some(key) } else { old_key };
    if let Some((stem, _)) = unused.as_deref().and_then(|k| k.rsplit_once('.'))
        && let Err(e) = storage.delete_prefix(stem).await
    {
        tracing::warn!(output_id, error = %format!("{e:#}"), "deleting an unused combined video failed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(start: i64, at: i64, len: i64, black: bool) -> Part {
        Part { start, at, len, black }
    }
    fn source(screen: bool, parts: Vec<Part>) -> Source {
        Source { name: "Ana".into(), screen, width: 1280, height: 720, parts }
    }
    fn timeline(sources: &[Source], options: Options) -> Vec<(i64, i64, Vec<usize>)> {
        let span = span(sources).unwrap();
        let clips: Vec<Clip> = sources.iter().enumerate().flat_map(|(i, s)| clips_of(i, s, span)).collect();
        scenes(sources, &clips, options, span, 10)
            .into_iter()
            .map(|s| (s.from, s.to, s.clips.iter().map(|&c| clips[c].source).collect()))
            .collect()
    }

    #[test]
    fn small_differences_do_not_change_the_picture() {
        let s = [source(false, vec![part(100, 0, 10_000, false)]), source(false, vec![part(700, 0, 8_500, false)])];
        assert_eq!(timeline(&s, Options::default()), [(0, 100, vec![0, 1])]);
    }

    #[test]
    fn late_joiners_and_early_leavers() {
        let s = [source(false, vec![part(0, 0, 60_000, false)]), source(false, vec![part(20_000, 0, 10_000, false)])];
        assert_eq!(
            timeline(&s, Options::default()),
            [(0, 200, vec![0]), (200, 300, vec![0, 1]), (300, 600, vec![0])]
        );
    }

    #[test]
    fn overlapping_parts_hand_over_to_the_newer_one() {
        let s = source(false, vec![part(0, 0, 5_200, false), part(5_000, 5_200, 5_000, false)]);
        let clips = clips_of(0, &s, (0, 10_000));
        assert_eq!((clips[0].from, clips[0].to, clips[0].hold_to), (0, 5_000, 5_000));
        assert_eq!((clips[1].from, clips[1].at, clips[1].to), (5_000, 5_200, 10_000));
    }

    #[test]
    fn cameras_off() {
        let s = [
            source(false, vec![part(0, 0, 10_000, false), part(10_000, 10_000, 10_000, true)]),
            source(false, vec![part(0, 0, 15_000, false), part(15_000, 15_000, 5_000, true)]),
        ];
        // Left out, until nobody is left.
        assert_eq!(
            timeline(&s, Options::default()),
            [(0, 100, vec![0, 1]), (100, 150, vec![1]), (150, 200, vec![0, 1])]
        );
        let shown = timeline(&s, Options { show_camera_off: true, ..Default::default() });
        assert!(shown.iter().all(|(_, _, who)| who == &[0, 1]));
    }

    #[test]
    fn a_shared_screen_comes_first() {
        let s = [source(false, vec![part(0, 0, 9_000, false)]), source(true, vec![part(3_000, 0, 3_000, false)])];
        assert_eq!(timeline(&s, Options::default()), [(0, 30, vec![0]), (30, 60, vec![1, 0]), (60, 90, vec![0])]);
    }

    #[test]
    fn tiles_stay_inside_and_apart() {
        for (w, h) in [(1280, 720), (1920, 1080)] {
            for screen in [false, true] {
                for n in 1..=12 {
                    let tiles = arrange(n, screen, w, h);
                    assert_eq!(tiles.len(), n);
                    for (i, a) in tiles.iter().enumerate() {
                        assert!(a.x >= 0 && a.y >= 0 && a.x + a.w <= w && a.y + a.h <= h, "{n} {screen} {a:?}");
                        assert!(a.w > 0 && a.h > 0, "{n} {screen} {a:?}");
                        assert!([a.x, a.y, a.w, a.h].iter().all(|v| v % 2 == 0), "{n} {screen} {a:?}");
                        for b in &tiles[i + 1..] {
                            let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y;
                            assert!(apart, "{n} {screen} {a:?} {b:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn upright_phones_are_not_cropped_to_a_sliver() {
        let phone = Source { width: 720, height: 1280, ..source(false, vec![]) };
        let (wide, tall) = (Rect { x: 0, y: 0, w: 1280, h: 720 }, Rect { x: 0, y: 0, w: 620, h: 696 });
        assert!(!fills(&phone, wide) && fills(&phone, tall));
        assert!(fills(&source(false, vec![]), tall) && !fills(&source(true, vec![]), wide));
    }
}
