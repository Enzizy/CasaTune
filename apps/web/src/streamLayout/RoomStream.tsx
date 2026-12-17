/**
 * A LiveKit room as its audience sees it: used by the page Egress captures for
 * livestreams (main.tsx) and by the webinar watch page.
 */
import { useEffect, useState, type ReactNode } from "react";
import {
  AudioTrack,
  VideoTrack,
  isTrackReference,
  useRoomContext,
  useRoomInfo,
  useSpeakingParticipants,
  useTracks,
} from "@livekit/components-react";
import { ParticipantKind, RoomEvent, Track } from "livekit-client";
import { getParticipantAvatar } from "@/lib/participantAvatar";
import { StreamLayout, normalizeLayout, type StreamTile } from "./StreamLayout";

interface LiveOptions {
  layout?: string;
  showCameraOff?: boolean;
}

/** `{"casatune":{"live":{...}}}` from room metadata, or null. */
const parseLive = (metadata: string | undefined): LiveOptions | null => {
  if (!metadata) return null;
  try {
    const live = (JSON.parse(metadata) as { casatune?: { live?: LiveOptions | null } })
      .casatune?.live;
    return live ?? null;
  } catch {
    return null;
  }
};

/** Identities of people the host put backstage; updates live. */
export const useBackstage = () => {
  const room = useRoomContext();
  // Re-render when anyone's attributes change or people come and go. The set
  // is read fresh on every render: people already in the room when we connect
  // arrive without a ParticipantConnected event.
  const [, setVersion] = useState(0);
  useEffect(() => {
    const bump = () => setVersion((v) => v + 1);
    const events = [
      RoomEvent.Connected,
      RoomEvent.ParticipantAttributesChanged,
      RoomEvent.ParticipantConnected,
      RoomEvent.ParticipantDisconnected,
    ] as const;
    events.forEach((e) => room.on(e, bump));
    return () => {
      events.forEach((e) => room.off(e, bump));
    };
  }, [room]);
  const hidden = new Set<string>();
  room.remoteParticipants.forEach((p) => {
    if (p.attributes.backstage === "true") hidden.add(p.identity);
  });
  return hidden;
};

/** Everyone's sound except people backstage (replaces RoomAudioRenderer). */
export const StreamAudio = () => {
  const backstage = useBackstage();
  const tracks = useTracks([Track.Source.Microphone, Track.Source.ScreenShareAudio, Track.Source.Unknown], {
    onlySubscribed: true,
  });
  return (
    <>
      {tracks
        .filter((ref) => ref.publication.kind === Track.Kind.Audio)
        .filter((ref) => !ref.participant.isLocal && !backstage.has(ref.participant.identity))
        .map((ref) => (
          <AudioTrack key={`${ref.participant.identity}:${ref.publication.trackSid}`} trackRef={ref} />
        ))}
    </>
  );
};

/** Keeps the last person who spoke in focus, so the picture doesn't jump to an empty frame in pauses. */
const useFocusIdentity = (backstage: Set<string>) => {
  const speakers = useSpeakingParticipants();
  const [focus, setFocus] = useState<string | null>(null);
  const loudest = speakers.find((p) => !p.isLocal && !backstage.has(p.identity))?.identity;
  useEffect(() => {
    if (loudest) setFocus(loudest);
  }, [loudest]);
  return focus;
};

/** The picture. `layout` is used until the room says which one to show. */
export const LiveTiles = ({
  layout: initialLayout,
  empty,
}: {
  layout?: string | null;
  empty?: ReactNode;
}) => {
  const { metadata } = useRoomInfo();
  const live = parseLive(metadata);
  const layout = normalizeLayout(live?.layout ?? initialLayout);
  const showCameraOff = live?.showCameraOff ?? false;
  const backstage = useBackstage();
  const focus = useFocusIdentity(backstage);

  const tracks = useTracks(
    [
      { source: Track.Source.Camera, withPlaceholder: true },
      { source: Track.Source.ScreenShare, withPlaceholder: false },
    ],
    { onlySubscribed: false },
  );

  const tiles: StreamTile[] = [];
  for (const ref of tracks) {
    const p = ref.participant;
    // Skip ourselves (the recorder) and other egress/agent bots.
    if (p.isLocal || p.kind === ParticipantKind.EGRESS || p.kind === ParticipantKind.AGENT) {
      continue;
    }
    if (backstage.has(p.identity)) continue;
    const base = {
      identity: p.identity,
      name: p.name || p.identity,
      avatar: getParticipantAvatar(p),
      speaking: p.isSpeaking,
      micMuted: !p.isMicrophoneEnabled,
    };
    const showing = isTrackReference(ref) && !ref.publication.isMuted;
    if (ref.source === Track.Source.ScreenShare) {
      if (!showing) continue;
      tiles.push({
        ...base,
        id: `${p.identity}:screen`,
        kind: "screen",
        video: <VideoTrack trackRef={ref} className="h-full w-full object-contain" />,
      });
    } else if (showing) {
      tiles.push({
        ...base,
        id: `${p.identity}:camera`,
        kind: "camera",
        video: <VideoTrack trackRef={ref} className="h-full w-full object-cover" />,
      });
    } else if (showCameraOff) {
      tiles.push({ ...base, id: `${p.identity}:camera`, kind: "avatar" });
    }
  }

  return <StreamLayout tiles={tiles} layout={layout} focusIdentity={focus} empty={empty} />;
};
