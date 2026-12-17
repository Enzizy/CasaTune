import type { CSSProperties, ReactNode } from "react";
import { MicOff } from "lucide-react";

/**
 * What viewers of a livestream see. Pure layout: tiles in, picture out. The
 * LiveKit wiring lives in main.tsx; ?demo=1 renders this with fake tiles.
 */

export type StreamLayoutName = "speaker" | "grid" | "single-speaker";

export interface StreamTile {
  /** Unique per tile: a person's camera and their screen share are two tiles. */
  id: string;
  /** Participant identity, used to follow the active speaker. */
  identity: string;
  name: string;
  avatar: string;
  speaking: boolean;
  micMuted: boolean;
  /** "avatar" = camera off, drawn as picture + name. */
  kind: "camera" | "screen" | "avatar";
  video?: ReactNode;
}

/** LiveKit's layout names, including the -light/-dark variants, mapped to ours. */
export const normalizeLayout = (layout: string | null | undefined): StreamLayoutName => {
  const base = (layout ?? "").replace(/-(light|dark)$/, "");
  return base === "grid" || base === "single-speaker" ? base : "speaker";
};

interface Arranged {
  main: StreamTile | null;
  /** Small tiles under the main one. */
  strip: StreamTile[];
  /** Equal tiles (grid layout); when set, main and strip are unused. */
  grid: StreamTile[] | null;
}

export const arrange = (
  tiles: StreamTile[],
  layout: StreamLayoutName,
  focusIdentity: string | null,
): Arranged => {
  const screens = tiles.filter((t) => t.kind === "screen");
  const people = tiles.filter((t) => t.kind !== "screen");

  // A screen share takes the main spot in every layout: that's what people
  // are looking at. Solo shows only the screen.
  if (screens.length > 0) {
    const [main, ...otherScreens] = screens;
    return {
      main,
      strip: layout === "single-speaker" ? [] : [...otherScreens, ...people],
      grid: null,
    };
  }
  if (layout === "grid") {
    return { main: null, strip: [], grid: people };
  }
  const main = people.find((t) => t.identity === focusIdentity) ?? people[0] ?? null;
  return {
    main,
    strip: layout === "single-speaker" ? [] : people.filter((t) => t !== main),
    grid: null,
  };
};

const initial = (name: string) => name.trim().charAt(0).toUpperCase() || "?";

/** Picture-and-name fill for someone with their camera off. */
const AvatarFill = ({ name, avatar }: { name: string; avatar: string }) => (
  <div className="absolute inset-0 flex items-center justify-center overflow-hidden">
    {avatar ? (
      <>
        <img
          src={avatar}
          alt=""
          referrerPolicy="no-referrer"
          className="absolute inset-0 h-full w-full scale-110 object-cover blur-3xl"
        />
        <div className="absolute inset-0 bg-black/50" />
        <img
          src={avatar}
          alt=""
          referrerPolicy="no-referrer"
          className="relative aspect-square w-[34cqmin] rounded-full object-cover shadow-2xl"
        />
      </>
    ) : (
      <>
        <div className="absolute inset-0 bg-gradient-to-br from-[#1b2333] to-[#101014]" />
        <div
          className="relative flex aspect-square w-[34cqmin] items-center justify-center rounded-full bg-brand font-semibold text-white shadow-2xl"
          style={{ fontSize: "15cqmin" }}
        >
          {initial(name)}
        </div>
      </>
    )}
  </div>
);

const pillText: CSSProperties = { fontSize: "clamp(11px, 4.2cqmin, 26px)" };

const Tile = ({ tile, className = "" }: { tile: StreamTile; className?: string }) => (
  <div
    className={`@container relative overflow-hidden rounded-[1.2vh] bg-[#141417] ${className}`}
  >
    {tile.kind === "avatar" ? (
      <AvatarFill name={tile.name} avatar={tile.avatar} />
    ) : (
      <div className={`absolute inset-0 ${tile.kind === "screen" ? "bg-black" : ""}`}>
        {tile.video}
      </div>
    )}

    {/* Speaking outline sits above the video. */}
    <div
      className={`pointer-events-none absolute inset-0 rounded-[1.2vh] border-[0.35vh] transition-colors duration-200 ${
        tile.speaking && tile.kind !== "screen" ? "border-[#4c8dff]" : "border-transparent"
      }`}
    />

    <div
      className="absolute bottom-[3cqmin] left-[3cqmin] flex max-w-[80%] items-center gap-[0.5em] rounded-full bg-black/60 px-[0.8em] py-[0.3em] font-medium text-white backdrop-blur"
      style={pillText}
    >
      {tile.micMuted && tile.kind !== "screen" && (
        <MicOff className="h-[1em] w-[1em] shrink-0 text-red-400" aria-label="Muted" />
      )}
      <span className="truncate">
        {tile.kind === "screen" ? `${tile.name}'s screen` : tile.name}
      </span>
    </div>
  </div>
);

const gridShape = (n: number) => {
  const cols = Math.ceil(Math.sqrt(n));
  return { cols, rows: Math.ceil(n / cols) };
};

/** Nobody to show: everyone has their camera off and the option is off. */
const AudioOnly = () => (
  <div className="flex h-full w-full flex-col items-center justify-center gap-[2vh] text-white/70">
    <img src="/logo/logo-dark.svg" alt="" className="h-[12vh] w-[12vh] opacity-90" />
    <div className="font-medium tracking-wide" style={{ fontSize: "2.6vh" }}>
      Audio only
    </div>
  </div>
);

export const StreamLayout = ({
  tiles,
  layout,
  focusIdentity,
  empty = <AudioOnly />,
}: {
  tiles: StreamTile[];
  layout: StreamLayoutName;
  focusIdentity: string | null;
  /** Shown when there's nobody to show. */
  empty?: ReactNode;
}) => {
  const { main, strip, grid } = arrange(tiles, layout, focusIdentity);

  return (
    <div className="dark fixed inset-0 overflow-hidden bg-[#0a0a0b] p-[1.6vh] font-sans">
      {grid ? (
        grid.length === 0 ? (
          empty
        ) : (
          <div
            className="grid h-full w-full gap-[1.6vh]"
            style={{
              gridTemplateColumns: `repeat(${gridShape(grid.length).cols}, minmax(0, 1fr))`,
              gridTemplateRows: `repeat(${gridShape(grid.length).rows}, minmax(0, 1fr))`,
            }}
          >
            {grid.map((t) => (
              <Tile key={t.id} tile={t} />
            ))}
          </div>
        )
      ) : !main ? (
        empty
      ) : (
        <div className="flex h-full w-full flex-col gap-[1.6vh]">
          <Tile tile={main} className="min-h-0 flex-1" />
          {strip.length > 0 && (
            <div className="flex h-[21%] shrink-0 justify-center gap-[1.6vh]">
              {strip.map((t) => (
                // 16:9 at full strip height (~20vh tall → 36vh wide), narrower
                // when there are too many people to fit.
                <Tile key={t.id} tile={t} className="h-full min-w-0 max-w-[36vh] flex-1" />
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
