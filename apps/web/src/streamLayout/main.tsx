/**
 * CasaTune's livestream layout page. LiveKit Egress opens it in a headless
 * browser, captures the screen and audio, and sends that to YouTube etc.
 *
 * Egress adds ?url=<livekit ws>&token=<recorder token>&layout=<name>. The page
 * joins as a hidden recorder, and tells Egress when to start and stop by
 * logging START_RECORDING / END_RECORDING to the console.
 *
 * Layout and "show people with camera off" come from room metadata, which the
 * server updates while live (see LiveKit::set_live_metadata), so changing them
 * doesn't reload the stream. People the host put backstage (participant
 * attribute backstage=true) are left out of both the picture and the sound.
 *
 * Open /stream-layout.html?demo=1 to see it with fake people. Demo options:
 * layout=speaker|grid|single-speaker, people=1..9, cameraOff=1, screen=1.
 */
import { StrictMode, useEffect, useRef } from "react";
import { createRoot } from "react-dom/client";
import { LiveKitRoom, useConnectionState } from "@livekit/components-react";
import { ConnectionState } from "livekit-client";
import { LiveTiles, StreamAudio } from "./RoomStream";
import { StreamLayout, normalizeLayout, type StreamTile } from "./StreamLayout";
import "@/styles/globals.css";

const params = new URLSearchParams(window.location.search);

/** Tells Egress to start capturing once we're in the room. */
const EgressSignal = () => {
  const connection = useConnectionState();
  const started = useRef(false);
  useEffect(() => {
    if (connection === ConnectionState.Connected && !started.current) {
      started.current = true;
      console.log("START_RECORDING");
    }
  }, [connection]);
  return null;
};

const LiveStream = ({ url, token }: { url: string; token: string }) => (
  <LiveKitRoom
    serverUrl={url}
    token={token}
    connect
    audio={false}
    video={false}
    onDisconnected={() => console.log("END_RECORDING")}
  >
    <StreamAudio />
    <EgressSignal />
    <LiveTiles layout={params.get("layout")} />
  </LiveKitRoom>
);

// ── Demo (design preview, no LiveKit) ─────────────────────────────────────

const DEMO_PEOPLE = ["Rodrick Buss", "Aaron Diaz", "Mia Santos", "Leo Park", "Ivy Chen", "Sam Ortiz", "Nora Quinn", "Theo Reyes", "Ada Lim"];
const DEMO_COLORS = ["#3a4a6b", "#5b3a52", "#2f5a4d", "#6b5a3a", "#3a5b6b", "#56406b", "#6b3a3a", "#3a6b45", "#4d4d6b"];

const FakeVideo = ({ color, label }: { color: string; label: string }) => (
  <div
    className="flex h-full w-full items-center justify-center text-white/40"
    style={{ background: `radial-gradient(circle at 50% 40%, ${color}, #0d0d10 75%)`, fontSize: "4cqmin" }}
  >
    {label}
  </div>
);

const DemoStream = () => {
  const count = Math.min(Math.max(Number(params.get("people") ?? 3), 1), DEMO_PEOPLE.length);
  const cameraOff = params.get("cameraOff") === "1";
  const tiles: StreamTile[] = DEMO_PEOPLE.slice(0, count).flatMap((name, i): StreamTile[] => {
    // Every other person has their camera off; the first is speaking.
    const hasCamera = i % 2 === 0;
    const base = { identity: name, name, avatar: "", speaking: i === 0, micMuted: i === 2 };
    if (hasCamera) {
      return [{ ...base, id: `${name}:camera`, kind: "camera", video: <FakeVideo color={DEMO_COLORS[i]} label="camera" /> }];
    }
    return cameraOff ? [{ ...base, id: `${name}:camera`, kind: "avatar" }] : [];
  });
  if (params.get("screen") === "1") {
    tiles.unshift({
      identity: DEMO_PEOPLE[1],
      name: DEMO_PEOPLE[1],
      avatar: "",
      speaking: false,
      micMuted: false,
      id: "screen",
      kind: "screen",
      video: <FakeVideo color="#1d2533" label="screen share" />,
    });
  }
  return <StreamLayout tiles={tiles} layout={normalizeLayout(params.get("layout"))} focusIdentity={DEMO_PEOPLE[0]} />;
};

const url = params.get("url");
const token = params.get("token");

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {params.get("demo") ? (
      <DemoStream />
    ) : url && token ? (
      <LiveStream url={url} token={token} />
    ) : (
      <div className="p-8 text-white">Missing url/token. Add ?demo=1 to preview.</div>
    )}
  </StrictMode>,
);
