/**
 * Teleprompter for hosts and co-hosts.
 *
 * A scrolling script pinned to the top centre of the stage, just under where
 * most webcams sit, so reading it keeps your eyes near the lens. It lives only
 * on this screen: nobody else in the call sees it, and recordings capture the
 * camera, not the screen, so it never ends up in a take or the livestream.
 *
 * The script is saved in this browser per space; speed and text size are
 * remembered across spaces.
 */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Minus, Pause, Pencil, Play, Plus, RotateCcw, X } from "lucide-react";

interface TeleprompterState {
  open: boolean;
  toggle: () => void;
  close: () => void;
}

const TeleprompterContext = createContext<TeleprompterState>({
  open: false,
  toggle: () => {},
  close: () => {},
});

export const useTeleprompter = () => useContext(TeleprompterContext);

export const TeleprompterProvider = ({ children }: { children: ReactNode }) => {
  const [open, setOpen] = useState(false);
  const toggle = useCallback(() => setOpen((o) => !o), []);
  const close = useCallback(() => setOpen(false), []);
  return (
    <TeleprompterContext.Provider value={{ open, toggle, close }}>
      {children}
    </TeleprompterContext.Provider>
  );
};

const SETTINGS_KEY = "casatune:teleprompter:settings";
const scriptKey = (spaceId: string) => `casatune:teleprompter:${spaceId}`;
const SPEEDS = { min: 1, max: 10 };
const SIZES = { min: 18, max: 60, step: 4 };
/** Pixels per second at speed 1. */
const PX_PER_SPEED = 10;

interface Settings {
  speed: number;
  size: number;
}

const loadSettings = (): Settings => {
  try {
    const s = JSON.parse(localStorage.getItem(SETTINGS_KEY) ?? "{}") as Partial<Settings>;
    return {
      speed: Math.min(SPEEDS.max, Math.max(SPEEDS.min, Number(s.speed) || 3)),
      size: Math.min(SIZES.max, Math.max(SIZES.min, Number(s.size) || 32)),
    };
  } catch {
    return { speed: 3, size: 32 };
  }
};

const IconButton = ({
  label,
  onClick,
  children,
  disabled,
}: {
  label: string;
  onClick: () => void;
  children: ReactNode;
  disabled?: boolean;
}) => (
  <button
    type="button"
    title={label}
    aria-label={label}
    onClick={onClick}
    disabled={disabled}
    className="flex size-8 items-center justify-center rounded-lg text-white/85 transition-colors hover:bg-white/15 hover:text-white disabled:opacity-40"
  >
    {children}
  </button>
);

export const TeleprompterOverlay = ({ spaceId }: { spaceId?: string }) => {
  const { open, close } = useTeleprompter();
  const key = scriptKey(spaceId ?? "default");
  const [script, setScript] = useState(() => localStorage.getItem(key) ?? "");
  const [editing, setEditing] = useState(() => !script.trim());
  const [playing, setPlaying] = useState(false);
  const [settings, setSettings] = useState(loadSettings);
  const scroller = useRef<HTMLDivElement>(null);

  useEffect(() => {
    localStorage.setItem(key, script);
  }, [key, script]);
  useEffect(() => {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings));
  }, [settings]);

  // Scroll smoothly while playing; stop at the end. Manual scrolling still
  // works, since each frame adds to wherever the text currently is.
  useEffect(() => {
    if (!playing || editing || !open) return;
    let last = performance.now();
    let carry = 0;
    let frame = requestAnimationFrame(function step(now) {
      const el = scroller.current;
      if (!el) return;
      carry += ((now - last) / 1000) * settings.speed * PX_PER_SPEED;
      last = now;
      const whole = Math.floor(carry);
      if (whole > 0) {
        el.scrollTop += whole;
        carry -= whole;
      }
      if (el.scrollTop + el.clientHeight >= el.scrollHeight - 1) {
        setPlaying(false);
        return;
      }
      frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  }, [playing, editing, open, settings.speed]);

  if (!open) return null;

  const restart = () => {
    scroller.current?.scrollTo({ top: 0 });
    setPlaying(false);
  };
  const changeSpeed = (d: number) =>
    setSettings((s) => ({ ...s, speed: Math.min(SPEEDS.max, Math.max(SPEEDS.min, s.speed + d)) }));
  const changeSize = (d: number) =>
    setSettings((s) => ({ ...s, size: Math.min(SIZES.max, Math.max(SIZES.min, s.size + d)) }));

  return (
    <div className="pointer-events-none absolute inset-x-0 top-2 z-30 flex justify-center px-2">
      <div
        className="pointer-events-auto flex w-full max-w-[720px] flex-col overflow-hidden rounded-2xl border border-white/10 bg-black/75 text-white shadow-2xl backdrop-blur-md"
        style={{ height: "clamp(220px, 42vh, 420px)" }}
        onKeyDown={(e) => {
          if (!editing && e.key === " ") {
            e.preventDefault();
            setPlaying((p) => !p);
          }
        }}
      >
        {editing ? (
          <textarea
            autoFocus
            value={script}
            onChange={(e) => setScript(e.target.value)}
            placeholder="Paste or type your script. Only you can see it."
            className="min-h-0 flex-1 resize-none bg-transparent p-5 text-base leading-7 text-white outline-none placeholder:text-white/45"
          />
        ) : (
          <div
            ref={scroller}
            tabIndex={0}
            className="relative min-h-0 flex-1 overflow-y-auto px-8 outline-none [scrollbar-width:none]"
            style={{
              maskImage: "linear-gradient(to bottom, transparent, black 18%, black 82%, transparent)",
              WebkitMaskImage: "linear-gradient(to bottom, transparent, black 18%, black 82%, transparent)",
            }}
          >
            {/* Padding lets the first and last lines reach the reading line. */}
            <p
              className="whitespace-pre-wrap py-[18vh] text-center font-semibold"
              style={{ fontSize: settings.size, lineHeight: 1.45 }}
            >
              {script}
            </p>
          </div>
        )}

        <div className="flex shrink-0 items-center gap-1 border-t border-white/10 px-2 py-1.5">
          {editing ? (
            <>
              <span className="px-2 text-xs text-white/60">Teleprompter · only you see this</span>
              <div className="flex-1" />
              <button
                type="button"
                onClick={() => {
                  setEditing(false);
                  setPlaying(false);
                }}
                disabled={!script.trim()}
                className="rounded-lg bg-white px-3 py-1.5 text-sm font-semibold text-black transition-opacity disabled:opacity-40"
              >
                Done
              </button>
            </>
          ) : (
            <>
              <IconButton label={playing ? "Pause (Space)" : "Play (Space)"} onClick={() => setPlaying((p) => !p)}>
                {playing ? <Pause size={17} /> : <Play size={17} />}
              </IconButton>
              <IconButton label="Back to the start" onClick={restart}>
                <RotateCcw size={16} />
              </IconButton>
              <div className="mx-1 h-5 w-px bg-white/15" />
              <IconButton label="Slower" onClick={() => changeSpeed(-1)} disabled={settings.speed <= SPEEDS.min}>
                <Minus size={15} />
              </IconButton>
              <span className="w-16 text-center text-xs tabular-nums text-white/75">Speed {settings.speed}</span>
              <IconButton label="Faster" onClick={() => changeSpeed(1)} disabled={settings.speed >= SPEEDS.max}>
                <Plus size={15} />
              </IconButton>
              <div className="mx-1 h-5 w-px bg-white/15" />
              <IconButton
                label="Smaller text"
                onClick={() => changeSize(-SIZES.step)}
                disabled={settings.size <= SIZES.min}
              >
                <span className="text-xs font-bold">A</span>
              </IconButton>
              <IconButton
                label="Bigger text"
                onClick={() => changeSize(SIZES.step)}
                disabled={settings.size >= SIZES.max}
              >
                <span className="text-base font-bold">A</span>
              </IconButton>
              <div className="flex-1" />
              <IconButton
                label="Edit script"
                onClick={() => {
                  setPlaying(false);
                  setEditing(true);
                }}
              >
                <Pencil size={15} />
              </IconButton>
            </>
          )}
          <IconButton label="Close teleprompter" onClick={close}>
            <X size={17} />
          </IconButton>
        </div>
      </div>
    </div>
  );
};
