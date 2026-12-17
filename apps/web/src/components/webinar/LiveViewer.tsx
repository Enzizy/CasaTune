import { useEffect, useRef, useState } from "react";
import { LiveKitRoom, useAudioPlayback, useRoomContext } from "@livekit/components-react";
import {
  DisconnectReason,
  RoomEvent,
  type RemoteParticipant,
  type RoomOptions,
} from "livekit-client";
import { Maximize, Minimize, Volume2 } from "lucide-react";
import { LiveTiles, StreamAudio, useBackstage } from "@/streamLayout/RoomStream";

interface Connection {
  url: string;
  token: string;
}

// Only fetch the picture size that's on screen: kinder to phones, and to the
// server, which sends every viewer their own copy.
const ROOM_OPTIONS: RoomOptions = { adaptiveStream: true };

/** Doesn't fetch the camera and sound of people the host put backstage. */
const SkipBackstage = () => {
  const room = useRoomContext();
  const backstage = useBackstage();
  const hidden = [...backstage].sort().join();
  useEffect(() => {
    const apply = (participant: RemoteParticipant) => {
      const wanted = !hidden.split(",").includes(participant.identity);
      participant.trackPublications.forEach((publication) => {
        if (publication.isDesired !== wanted) publication.setSubscribed(wanted);
      });
    };
    const onPublished = (_: unknown, participant: RemoteParticipant) => apply(participant);
    room.remoteParticipants.forEach(apply);
    room.on(RoomEvent.TrackPublished, onPublished);
    return () => {
      room.off(RoomEvent.TrackPublished, onPublished);
    };
  }, [room, hidden]);
  return null;
};

/** Browsers may block sound until a click, e.g. when the page went live by itself. */
const SoundButton = () => {
  const { canPlayAudio, startAudio } = useAudioPlayback(useRoomContext());
  if (canPlayAudio) return null;
  return (
    <div className="absolute inset-0 z-20 flex items-center justify-center bg-black/60">
      <button
        type="button"
        onClick={() => void startAudio()}
        className="flex h-12 cursor-pointer items-center gap-2.5 rounded-full bg-white px-6 text-base font-semibold text-black"
      >
        <Volume2 size={20} />
        Turn on sound
      </button>
    </div>
  );
};

const FullscreenButton = ({ target }: { target: React.RefObject<HTMLDivElement | null> }) => {
  const [on, setOn] = useState(false);
  useEffect(() => {
    const sync = () => setOn(!!document.fullscreenElement);
    document.addEventListener("fullscreenchange", sync);
    return () => document.removeEventListener("fullscreenchange", sync);
  }, []);
  // iPhones can't make a page full screen.
  if (!document.fullscreenEnabled) return null;
  return (
    <button
      type="button"
      onClick={() =>
        void (on ? document.exitFullscreen() : target.current?.requestFullscreen())
      }
      aria-label={on ? "Leave full screen" : "Full screen"}
      className="flex size-9 shrink-0 cursor-pointer items-center justify-center rounded-full bg-black/60 text-white backdrop-blur transition-colors hover:bg-black/80"
    >
      {on ? <Minimize size={16} /> : <Maximize size={16} />}
    </button>
  );
};

/** The live show, filling the window. */
const LiveViewer = ({
  title,
  live,
  onLeft,
}: {
  title: string;
  live: Connection;
  /** Disconnected: find out whether the webinar ended. */
  onLeft: () => void;
}) => {
  const frameRef = useRef<HTMLDivElement>(null);
  // The page gets a fresh token with every check-in; the one we joined with
  // stays until we have to join again.
  const [connection, setConnection] = useState(live);
  const [elsewhere, setElsewhere] = useState(false);
  const [lost, setLost] = useState(false);

  // Dropped out while it's still on: go back in with the newest token.
  useEffect(() => {
    if (!lost || live.token === connection.token) return;
    const timer = window.setTimeout(() => {
      setLost(false);
      setConnection(live);
    }, 2_000);
    return () => window.clearTimeout(timer);
  }, [lost, live, connection.token]);

  // Keep asking for a token until we're back.
  useEffect(() => {
    if (!lost) return;
    const timer = window.setInterval(onLeft, 5_000);
    return () => window.clearInterval(timer);
  }, [lost, onLeft]);

  if (elsewhere) {
    return (
      <main className="dark fixed inset-0 flex flex-col items-center justify-center gap-4 bg-[#0a0a0b] p-6 text-center text-white">
        <p className="text-base">You're watching this in another tab or device.</p>
        <button
          type="button"
          onClick={() => {
            setElsewhere(false);
            setConnection(live);
          }}
          className="h-10 cursor-pointer rounded-lg bg-white px-5 text-sm font-semibold text-black"
        >
          Watch here instead
        </button>
      </main>
    );
  }

  return (
    <main ref={frameRef} className="dark fixed inset-0 bg-[#0a0a0b]">
      {lost ? (
        <div className="flex h-full items-center justify-center text-base text-white/70">
          Reconnecting…
        </div>
      ) : (
        <LiveKitRoom
          key={connection.token}
          serverUrl={connection.url}
          token={connection.token}
          options={ROOM_OPTIONS}
          connect
          audio={false}
          video={false}
          onError={() => {
            setLost(true);
            onLeft();
          }}
          onDisconnected={(reason) => {
            // Our own doing (leaving the page).
            if (reason === DisconnectReason.CLIENT_INITIATED) return;
            if (reason === DisconnectReason.DUPLICATE_IDENTITY) {
              setElsewhere(true);
              return;
            }
            setLost(true);
            onLeft();
          }}
        >
          <SkipBackstage />
          <StreamAudio />
          <LiveTiles
            empty={
              <div className="flex h-full items-center justify-center text-center text-lg font-medium text-white/70">
                The speakers will be right back
              </div>
            }
          />
          <SoundButton />
        </LiveKitRoom>
      )}
      <div className="pointer-events-none absolute inset-x-0 top-0 z-10 flex items-center gap-3 p-4">
        <span className="flex h-9 min-w-0 items-center gap-2.5 rounded-full bg-black/60 pl-3 pr-4 text-sm font-medium text-white backdrop-blur">
          <span className="rounded bg-red-600 px-1.5 py-0.5 text-xs font-semibold">LIVE</span>
          <span className="truncate">{title}</span>
        </span>
        <span className="pointer-events-auto ml-auto">
          <FullscreenButton target={frameRef} />
        </span>
      </div>
    </main>
  );
};

export default LiveViewer;
