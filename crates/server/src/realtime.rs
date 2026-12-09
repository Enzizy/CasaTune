//! Socket.IO for app events LiveKit doesn't carry: recording start/stop/pause,
//! clock sync and upload progress. Wire-compatible with the web client in
//! `apps/web/src/context/socket.tsx`.
//!
//! Start/stop/pause are only ever published by the server after the
//! authenticated API call commits; clients can't emit them, so knowing a room
//! code isn't enough to start or stop anyone's recording.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};
use socketioxide::{
    SocketIo,
    extract::{AckSender, Data, SocketRef},
    layer::SocketIoLayer,
};

use crate::state::AppState;

#[derive(Clone)]
pub struct Realtime {
    io: SocketIo,
}

impl Realtime {
    pub fn new() -> (SocketIoLayer, Self) {
        let (layer, io) = SocketIo::new_layer();
        (layer, Self { io })
    }

    fn emit(&self, room: &str, event: &'static str, payload: Value) {
        if room.is_empty() {
            return;
        }
        let io = self.io.clone();
        let room = room.to_string();
        tokio::spawn(async move {
            if let Err(e) = io.to(room).emit(event, &payload).await {
                tracing::warn!(error = %e, event, "socket broadcast failed");
            }
        });
    }

    pub fn recording_started(&self, room: &str, payload: Value) {
        self.emit(room, "recording-started", payload);
    }

    pub fn recording_stopped(&self, room: &str, session_id: &str) {
        self.emit(room, "recording-stopped", json!(session_id));
    }

    pub fn recording_pause_changed(&self, room: &str, payload: Value) {
        self.emit(room, "recording-pause-changed", payload);
    }

    /// Register the event handlers. Needs the finished `AppState`, which
    /// itself holds this `Realtime`, so it's a separate step.
    pub fn attach(&self, st: AppState) {
        self.io.ns("/", async move |s: SocketRef| on_connect(s, st.clone()));
    }
}

#[derive(Clone)]
struct Membership {
    identity: Option<String>,
}

type Memberships = Arc<Mutex<HashMap<String, Membership>>>;

fn on_connect(s: SocketRef, st: AppState) {
    // Server wall-clock for the client's NTP-style offset estimate: every
    // recording timestamp is expressed in server time.
    s.on("time:sync", async |ack: AckSender| {
        let _ = ack.send(&chrono::Utc::now().timestamp_millis());
    });

    // Rooms this socket proved membership of (room code → participant).
    let memberships: Memberships = Arc::default();

    // join-room(roomCode, participantSessionId, ack): the room code is shared
    // freely, so the caller must also hold the private session id of an active
    // participant. A live take is replayed so a (re)joiner starts recording.
    {
        let st = st.clone();
        let memberships = memberships.clone();
        s.on(
            "join-room",
            async move |s: SocketRef, Data((room, session_id)): Data<(String, String)>, ack: AckSender| {
                let joined = join_room(&st, &s, &memberships, &room, &session_id).await;
                let _ = ack.send(&joined.is_some());
                if let Some(Some(payload)) = joined {
                    let _ = s.emit("recording-started", &payload);
                }
            },
        );
    }

    {
        let memberships = memberships.clone();
        s.on("leave-room", async move |s: SocketRef, Data(room): Data<String>| {
            memberships.lock().unwrap().remove(&room);
            s.leave(room);
        });
    }

    // A participant's post-stop upload progress, relayed so the host can watch
    // everyone's tracks land. The identity comes from the verified membership.
    s.on(
        "recording-upload-progress",
        async move |s: SocketRef, Data((room, data)): Data<(String, Value)>| {
            let Some(member) = memberships.lock().unwrap().get(&room).cloned() else {
                return;
            };
            let Some(identity) = member
                .identity
                .clone()
                .or_else(|| data.get("identity").and_then(Value::as_str).map(String::from))
            else {
                return;
            };
            let (Some(session_id), Some(progress)) = (
                data.get("sessionId").and_then(Value::as_str),
                data.get("progress").and_then(Value::as_f64).filter(|p| p.is_finite()),
            ) else {
                return;
            };
            let mut out = json!({
                "identity": identity,
                "sessionId": session_id,
                "progress": progress.clamp(0.0, 100.0),
                "done": data.get("done").and_then(Value::as_bool) == Some(true),
            });
            if let (Some(up), Some(total)) = (
                data.get("uploaded").and_then(Value::as_u64),
                data.get("total").and_then(Value::as_u64),
            ) && up <= total
            {
                out["uploaded"] = json!(up);
                out["total"] = json!(total);
            }
            let _ = s.broadcast().to(room).emit("participant-upload-progress", &out).await;
        },
    );
}

/// `None` = not allowed. `Some(payload)` = joined, with the live take to
/// replay if there is one.
async fn join_room(
    st: &AppState,
    s: &SocketRef,
    memberships: &Memberships,
    room: &str,
    session_id: &str,
) -> Option<Option<Value>> {
    if room.is_empty() || session_id.is_empty() {
        return None;
    }
    let row: Option<(Option<String>, String)> = sqlx::query_as(
        "SELECT p.livekit_identity, s.id FROM space_participants p
           JOIN spaces s ON s.id = p.space_id
          WHERE s.join_code = $1 AND p.participant_session_id = $2 AND p.is_active
          LIMIT 1",
    )
    .bind(room)
    .bind(session_id)
    .fetch_optional(&st.db)
    .await
    .map_err(|e| tracing::error!(error = %e, "socket room lookup failed"))
    .ok()
    .flatten();
    let (identity, space_id) = row?;

    memberships
        .lock()
        .unwrap()
        .insert(room.to_string(), Membership { identity });
    s.join(room.to_string());

    let live = crate::recordings::active_session(st, &space_id)
        .await
        .ok()
        .flatten()
        .map(|session| crate::recordings::started_payload(&session));
    Some(live)
}
