//! LiveKit: room access tokens and Egress (livestreaming to RTMP).

use std::{collections::HashMap, time::Duration};

use anyhow::{Context, Result};
use livekit_api::{
    access_token::{AccessToken, TokenVerifier, VideoGrants},
    services::{
        egress::{EgressClient, EgressOutput, RoomCompositeOptions, encoding},
        room::{RoomClient, UpdateParticipantOptions},
    },
    webhooks::WebhookReceiver,
};
use livekit_protocol as proto;

use crate::config::LiveKitConfig;

pub struct LiveKit {
    pub cfg: LiveKitConfig,
    egress: EgressClient,
    rooms: RoomClient,
}

pub struct JoinToken {
    pub url: String,
    pub room: String,
    pub token: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// Picture quality for a livestream.
#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StreamQuality {
    /// The default: 1080p needs about twice the CPU, more than a shared
    /// server's capped egress (EGRESS_CPUS=2) can give without dropping frames.
    #[default]
    P720,
    P1080,
}

impl StreamQuality {
    /// As stored in `live_streams.quality` (same as the JSON form).
    pub fn as_db(self) -> &'static str {
        match self {
            Self::P720 => "p720",
            Self::P1080 => "p1080",
        }
    }

    pub fn from_db(value: &str) -> Self {
        if value == "p720" { Self::P720 } else { Self::P1080 }
    }
}

impl LiveKit {
    pub fn new(cfg: LiveKitConfig) -> Self {
        let egress = EgressClient::with_api_key(&cfg.api_url, &cfg.api_key, &cfg.api_secret)
            .with_failover(false)
            .with_request_timeout(Duration::from_secs(20));
        let rooms = RoomClient::with_api_key(&cfg.api_url, &cfg.api_key, &cfg.api_secret);
        Self { cfg, egress, rooms }
    }

    pub fn room_name(space_id: &str) -> String {
        format!("space:{space_id}")
    }

    /// Token for one participant. Hosts and co-hosts are room admins.
    pub fn join_token(
        &self,
        room: &str,
        identity: &str,
        display_name: &str,
        is_admin: bool,
        attributes: HashMap<String, String>,
    ) -> Result<JoinToken> {
        let ttl = Duration::from_secs(self.cfg.token_ttl_secs);
        let metadata = serde_json::to_string(&attributes)?;
        let token = AccessToken::with_api_key(&self.cfg.api_key, &self.cfg.api_secret)
            .with_identity(identity)
            .with_name(display_name)
            .with_ttl(ttl)
            .with_metadata(&metadata)
            .with_attributes(attributes)
            .with_grants(VideoGrants {
                room: room.to_string(),
                room_join: true,
                room_admin: is_admin,
                can_publish: Some(true),
                can_subscribe: Some(true),
                can_publish_data: Some(true),
                can_update_own_metadata: Some(true),
                can_publish_sources: vec![
                    "camera".into(),
                    "microphone".into(),
                    "screen_share".into(),
                    "screen_share_audio".into(),
                ],
                ..Default::default()
            })
            .to_jwt()
            .context("signing LiveKit token")?;
        Ok(JoinToken {
            url: self.cfg.public_url.clone(),
            room: room.to_string(),
            token,
            expires_at: chrono::Utc::now() + chrono::Duration::seconds(self.cfg.token_ttl_secs as i64),
        })
    }

    /// Token for someone watching a webinar: sees and hears the room, can't
    /// send anything, and isn't shown to the people in it. Short, because it
    /// only has to last until they connect.
    pub fn viewer_token(&self, room: &str, identity: &str, name: &str) -> Result<JoinToken> {
        let ttl = Duration::from_secs(120);
        let token = AccessToken::with_api_key(&self.cfg.api_key, &self.cfg.api_secret)
            .with_identity(identity)
            .with_name(name)
            .with_ttl(ttl)
            .with_grants(VideoGrants {
                room: room.to_string(),
                room_join: true,
                hidden: true,
                can_publish: Some(false),
                can_publish_data: Some(false),
                can_update_own_metadata: Some(false),
                can_subscribe: Some(true),
                ..Default::default()
            })
            .to_jwt()
            .context("signing LiveKit viewer token")?;
        Ok(JoinToken {
            url: self.cfg.public_url.clone(),
            room: room.to_string(),
            token,
            expires_at: chrono::Utc::now() + ttl,
        })
    }

    /// Everyone watching a webinar, out.
    pub async fn remove_viewers(&self, room: &str) {
        match self.rooms.list_participants(room).await {
            Ok(people) => {
                for p in people {
                    if p.identity.starts_with(crate::webinars::VIEWER_PREFIX) {
                        self.remove(room, &p.identity).await;
                    }
                }
            }
            Err(e) => tracing::debug!(error = ?e, room, "list_participants failed"),
        }
    }

    /// Mixes the room and pushes it to every URL. The picture comes from our
    /// stream layout page when EGRESS_TEMPLATE_URL is set, else LiveKit's.
    /// RTMP platforms need AAC audio and a 2-second keyframe interval.
    pub async fn start_stream(
        &self,
        room: &str,
        rtmp_urls: Vec<String>,
        layout: &str,
        quality: StreamQuality,
    ) -> Result<proto::EgressInfo> {
        let base = match quality {
            StreamQuality::P720 => encoding::H264_720P_30,
            StreamQuality::P1080 => encoding::H264_1080P_30,
        };
        let options = RoomCompositeOptions {
            layout: layout.to_string(),
            encoding: encoding::EncodingOptions {
                audio_codec: proto::AudioCodec::Aac,
                audio_frequency: 48000,
                audio_bitrate: 160,
                keyframe_interval: 2.0,
                ..base
            },
            custom_base_url: self.cfg.egress_template_url.clone().unwrap_or_default(),
            ..Default::default()
        };
        let output = EgressOutput::Stream(proto::StreamOutput {
            protocol: proto::StreamProtocol::Rtmp as i32,
            urls: rtmp_urls,
            ..Default::default()
        });
        self.egress
            .start_room_composite_egress(room, vec![output], options)
            .await
            .context("LiveKit egress refused to start the stream")
    }

    pub async fn update_stream(
        &self,
        egress_id: &str,
        add: Vec<String>,
        remove: Vec<String>,
    ) -> Result<proto::EgressInfo> {
        self.egress
            .update_stream(egress_id, add, remove)
            .await
            .context("updating stream outputs")
    }

    pub async fn update_layout(&self, egress_id: &str, layout: &str) -> Result<proto::EgressInfo> {
        self.egress
            .update_layout(egress_id, layout)
            .await
            .context("updating stream layout")
    }

    pub async fn stop_egress(&self, egress_id: &str) -> Result<proto::EgressInfo> {
        self.egress.stop_egress(egress_id).await.context("stopping egress")
    }

    /// Room metadata is how every participant learns the show is live: the
    /// LiveKit client fires RoomMetadataChanged on all of them. Our stream
    /// layout page reads its layout and options from it too. Shape:
    /// `{"casatune":{"live":{"startedAt":"...","layout":"speaker","showCameraOff":false}}}`
    /// or `{"casatune":{"live":null}}`. Fails quietly if the room is gone.
    pub async fn set_live_metadata(&self, room: &str, live: Option<serde_json::Value>) {
        let metadata = serde_json::json!({ "casatune": { "live": live } }).to_string();
        if let Err(e) = self.rooms.update_room_metadata(room, &metadata).await {
            tracing::debug!(error = ?e, room, "update_room_metadata failed");
        }
    }

    /// Change a connected participant's attributes (role, backstage). Every
    /// client and the stream layout page see the change live. Someone not
    /// connected right now picks the stored values up when they rejoin.
    pub async fn set_attributes(&self, room: &str, identity: &str, attributes: HashMap<String, String>) {
        let options = UpdateParticipantOptions { attributes, ..Default::default() };
        if let Err(e) = self.rooms.update_participant(room, identity, options).await {
            tracing::debug!(error = ?e, room, identity, "update_participant failed (not connected?)");
        }
    }

    /// Disconnect someone from the call.
    pub async fn remove(&self, room: &str, identity: &str) {
        if let Err(e) = self.rooms.remove_participant(room, identity).await {
            tracing::debug!(error = ?e, room, identity, "remove_participant failed (not connected?)");
        }
    }

    /// Turn a participant's camera or mic off from the host side. (Turning one
    /// back ON can't be forced; the client asks the person instead.)
    pub async fn mute_source(&self, room: &str, identity: &str, source: proto::TrackSource, muted: bool) -> Result<bool> {
        let info = self.rooms.get_participant(room, identity).await.context("participant not in the call")?;
        let mut changed = false;
        for track in info.tracks.iter().filter(|t| t.source == source as i32) {
            self.rooms
                .mute_published_track(room, identity, &track.sid, muted)
                .await
                .context("muting track")?;
            changed = true;
        }
        Ok(changed)
    }

    pub fn webhook_receiver(&self) -> WebhookReceiver {
        WebhookReceiver::new(TokenVerifier::with_api_key(&self.cfg.api_key, &self.cfg.api_secret))
    }
}
