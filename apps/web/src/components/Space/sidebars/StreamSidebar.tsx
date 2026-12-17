/**
 * Studio sidebar for livestreaming.
 *
 * Hosts and co-hosts pick destinations, layout, quality and whether people
 * with their camera off are shown, go live, then watch per-destination status,
 * add or drop destinations mid-show, change the layout options and end the
 * stream. Everyone else only sees whether the show is live.
 */

import { useLocalParticipant } from "@livekit/components-react";
import {
  ArrowUpRight,
  Check,
  Loader2,
  Plus,
  Radio,
  RefreshCw,
  X,
} from "lucide-react";
import React, { useEffect, useMemo, useState } from "react";

import WebinarPanel from "@/components/Space/livestream/WebinarPanel";
import PlatformIcon from "@/components/streaming/PlatformIcon";
import { useNow } from "@/hooks/useNow";
import {
  LAYOUTS,
  apiErrorMessage,
  formatElapsed,
  useChangeStreamDestinations,
  useRoomLiveState,
  useSpaceStream,
  useStartStream,
  useStopStream,
  useStreamDestinations,
  useUpdateStreamOptions,
  type LiveStream,
  type StreamDestination,
  type StreamLayout,
  type StreamQuality,
} from "@/hooks/useStreaming";
import { toast } from "@/lib/toast";
import { cn } from "@/lib/utils";

interface StreamSidebarProps {
  onClose: () => void;
  spaceId: string | undefined;
  isHost: boolean;
}

const SETTINGS_URL = "/dashboard/settings?section=streaming";

const SectionTitle = ({ children }: { children: React.ReactNode }) => (
  <p className="mb-2 text-xs font-medium uppercase tracking-wide text-fg-subtle">
    {children}
  </p>
);

/** Two or three options in one rounded track. */
const Segmented = <T extends string>({
  value,
  options,
  onChange,
  disabled,
  label,
}: {
  value: T;
  options: { id: T; label: string; hint?: string }[];
  onChange: (value: T) => void;
  disabled?: boolean;
  label: string;
}) => (
  <div role="radiogroup" aria-label={label} className="flex gap-1 rounded-xl border border-border bg-background p-1">
    {options.map((option) => (
      <button
        key={option.id}
        type="button"
        role="radio"
        aria-checked={value === option.id}
        title={option.hint}
        disabled={disabled}
        onClick={() => onChange(option.id)}
        className={cn(
          "h-8 flex-1 cursor-pointer rounded-lg text-sm font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-50",
          value === option.id
            ? "bg-muted text-foreground"
            : "text-fg-muted hover:text-foreground",
        )}
      >
        {option.label}
      </button>
    ))}
  </div>
);

/** On/off row with a description. */
const Switch = ({
  checked,
  onChange,
  disabled,
  label,
  description,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  label: string;
  description: string;
}) => (
  <button
    type="button"
    role="switch"
    aria-checked={checked}
    disabled={disabled}
    onClick={() => onChange(!checked)}
    className="flex w-full cursor-pointer items-start gap-3 rounded-xl border border-border bg-background px-3 py-2.5 text-left transition-colors hover:border-fg-faint disabled:cursor-not-allowed disabled:opacity-50"
  >
    <span className="min-w-0 flex-1">
      <span className="block text-sm font-medium text-foreground">{label}</span>
      <span className="mt-0.5 block text-xs leading-5 text-fg-subtle">{description}</span>
    </span>
    <span
      className={cn(
        "mt-0.5 flex h-5 w-9 shrink-0 items-center rounded-full p-0.5 transition-colors",
        checked ? "bg-brand" : "bg-muted",
      )}
    >
      <span
        className={cn(
          "size-4 rounded-full bg-white shadow transition-transform",
          checked && "translate-x-4",
        )}
      />
    </span>
  </button>
);

const CAMERA_OFF_LABEL = "Show people with camera off";
const CAMERA_OFF_HINT =
  "As their profile picture and name. When off, viewers only see cameras and screen shares.";

const QUALITIES: { id: StreamQuality; label: string; hint: string }[] = [
  { id: "p720", label: "720p", hint: "1280×720 at 30 fps, about 3 Mbps" },
  { id: "p1080", label: "1080p", hint: "1920×1080 at 30 fps, about 4.5 Mbps" },
];
const HD_HINT =
  "1080p needs about twice the server power of 720p. On a shared server it can stutter or drop sound, so use it only if the server has room to spare.";

const EmptyDestinations = ({ onRefresh, refreshing }: { onRefresh: () => void; refreshing: boolean }) => (
  <div className="flex flex-col items-center gap-3 rounded-xl border border-dashed border-border p-5 text-center">
    <div className="flex gap-2">
      <PlatformIcon platform="YOUTUBE" size={18} />
      <PlatformIcon platform="FACEBOOK" size={18} />
      <PlatformIcon platform="TWITCH" size={18} />
    </div>
    <p className="text-sm text-fg-muted">
      You haven't saved anywhere to stream to yet. Add a YouTube, Facebook,
      Twitch or RTMP destination in Settings. It opens in a new tab, so you stay
      in the studio.
    </p>
    <div className="flex gap-2">
      <a
        href={SETTINGS_URL}
        target="_blank"
        rel="noreferrer"
        className="inline-flex h-8 items-center gap-1 rounded-lg bg-muted px-3 text-xs font-medium text-foreground hover:opacity-80"
      >
        Add a destination
        <ArrowUpRight size={13} />
      </a>
      <button
        type="button"
        onClick={onRefresh}
        disabled={refreshing}
        className="inline-flex h-8 cursor-pointer items-center gap-1 rounded-lg px-3 text-xs font-medium text-fg-muted hover:text-foreground"
      >
        <RefreshCw size={13} className={cn(refreshing && "animate-spin")} />
        Refresh
      </button>
    </div>
  </div>
);

// ── Not live: set up and go ───────────────────────────────────────────────

const GoLivePanel = ({ spaceId }: { spaceId: string }) => {
  const destinations = useStreamDestinations();
  const start = useStartStream(spaceId);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [layout, setLayout] = useState<StreamLayout>("speaker");
  const [quality, setQuality] = useState<StreamQuality>("p720");
  const [showCameraOff, setShowCameraOff] = useState(false);

  // With a single saved destination there's nothing to choose: tick it.
  const onlyDestination = destinations.data?.length === 1 ? destinations.data[0].id : null;
  useEffect(() => {
    if (onlyDestination) setSelected((prev) => (prev.size === 0 ? new Set([onlyDestination]) : prev));
  }, [onlyDestination]);

  const toggle = (id: string) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const goLive = () =>
    start.mutate(
      { destinationIds: [...selected], layout, quality, showCameraOff },
      {
        onSuccess: () => toast.success("Going live…"),
        onError: (error) => toast.error(apiErrorMessage(error, "Couldn't start the stream."), 8000),
      },
    );

  const list = destinations.data ?? [];

  return (
    <div className="flex flex-col gap-5">
      <div>
        <SectionTitle>Stream to</SectionTitle>
        {destinations.isLoading ? (
          <div className="flex flex-col gap-2">
            <div className="h-12 animate-pulse rounded-xl bg-background" />
            <div className="h-12 animate-pulse rounded-xl bg-background" />
          </div>
        ) : list.length === 0 ? (
          <EmptyDestinations
            onRefresh={() => void destinations.refetch()}
            refreshing={destinations.isFetching}
          />
        ) : (
          <ul className="flex flex-col gap-1.5">
            {list.map((d) => {
              const checked = selected.has(d.id);
              return (
                <li key={d.id}>
                  <button
                    type="button"
                    role="checkbox"
                    aria-checked={checked}
                    onClick={() => toggle(d.id)}
                    className={cn(
                      "flex w-full cursor-pointer items-center gap-3 rounded-xl border bg-background px-3 py-2.5 text-left transition-colors",
                      checked ? "border-brand ring-1 ring-brand" : "border-border hover:border-fg-faint",
                    )}
                  >
                    <PlatformIcon platform={d.platform} size={18} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm font-medium text-foreground">{d.name}</span>
                      <span className="block truncate font-mono text-[0.7rem] text-fg-subtle">
                        key {d.streamKeyHint}
                      </span>
                    </span>
                    <span
                      className={cn(
                        "flex size-5 shrink-0 items-center justify-center rounded-md border transition-colors",
                        checked ? "border-brand bg-brand text-white" : "border-border",
                      )}
                    >
                      {checked && <Check size={13} strokeWidth={3} />}
                    </span>
                  </button>
                </li>
              );
            })}
            <li>
              <a
                href={SETTINGS_URL}
                target="_blank"
                rel="noreferrer"
                className="mt-1 inline-flex items-center gap-1 text-xs text-fg-subtle hover:text-foreground"
              >
                Manage destinations
                <ArrowUpRight size={12} />
              </a>
            </li>
          </ul>
        )}
      </div>

      <div>
        <SectionTitle>Layout</SectionTitle>
        <Segmented label="Stream layout" value={layout} options={LAYOUTS} onChange={setLayout} />
        <p className="mt-1.5 text-xs text-fg-subtle">
          {LAYOUTS.find((l) => l.id === layout)?.hint}. You can change it while live.
        </p>
      </div>

      <div>
        <SectionTitle>Quality</SectionTitle>
        <Segmented label="Stream quality" value={quality} options={QUALITIES} onChange={setQuality} />
        {quality === "p1080" && <p className="mt-1.5 text-xs text-fg-subtle">{HD_HINT}</p>}
      </div>

      <Switch
        checked={showCameraOff}
        onChange={setShowCameraOff}
        label={CAMERA_OFF_LABEL}
        description={CAMERA_OFF_HINT}
      />

      <div className="flex flex-col gap-2">
        <button
          type="button"
          onClick={goLive}
          disabled={selected.size === 0 || start.isPending}
          className="flex h-11 cursor-pointer items-center justify-center gap-2 rounded-xl bg-red-600 text-sm font-semibold text-white transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-40"
        >
          {start.isPending ? <Loader2 size={16} className="animate-spin" /> : <Radio size={16} />}
          {start.isPending
            ? "Starting…"
            : selected.size > 1
              ? `Go live on ${selected.size} destinations`
              : "Go live"}
        </button>
        <p className="text-center text-xs leading-5 text-fg-subtle">
          {list.length > 0 && selected.size === 0
            ? "Pick at least one destination above to go live."
            : "Viewers see the studio mix: cameras, screen shares and everyone's audio. Everyone here gets a LIVE badge."}
        </p>
      </div>
    </div>
  );
};

// ── Live: monitor and adjust ──────────────────────────────────────────────

const TARGET_STATUS = {
  ACTIVE: { label: "Streaming", dot: "bg-emerald-500" },
  FAILED: { label: "Failed", dot: "bg-red-500" },
  REMOVED: { label: "Removed", dot: "bg-fg-faint" },
} as const;

const LivePanel = ({ spaceId, stream }: { spaceId: string; stream: LiveStream }) => {
  const destinations = useStreamDestinations();
  const change = useChangeStreamDestinations(spaceId);
  const updateOptions = useUpdateStreamOptions(spaceId);
  const stop = useStopStream(spaceId);
  const [confirmEnd, setConfirmEnd] = useState(false);
  const now = useNow();

  const starting = stream.status === "STARTING";
  const visibleTargets = stream.targets.filter((t) => t.status !== "REMOVED");
  const activeCount = stream.targets.filter((t) => t.status === "ACTIVE").length;
  const available = useMemo<StreamDestination[]>(() => {
    // Failed targets stay in the list with their own Retry button.
    const inUse = new Set(
      stream.targets.filter((t) => t.status !== "REMOVED").map((t) => t.destinationId),
    );
    return (destinations.data ?? []).filter((d) => !inUse.has(d.id));
  }, [destinations.data, stream.targets]);

  const onChangeError = (error: unknown) =>
    toast.error(apiErrorMessage(error, "Couldn't change the destinations."), 6000);

  // A failed push can't simply be re-added (Egress still lists its URL), so
  // drop it and add it back.
  const [retrying, setRetrying] = useState<string | null>(null);
  const retry = async (destinationId: string, name: string) => {
    setRetrying(destinationId);
    try {
      await change.mutateAsync({ remove: [destinationId] });
      await change.mutateAsync({ add: [destinationId] });
      toast.success(`Reconnecting to ${name}…`);
    } catch (error) {
      onChangeError(error);
    } finally {
      setRetrying(null);
    }
  };

  return (
    <div className="flex flex-col gap-5">
      {/* Status */}
      <div
        className={cn(
          "flex items-center justify-between rounded-xl border p-4",
          starting ? "border-amber-500/30 bg-amber-500/10" : "border-red-500/30 bg-red-500/10",
        )}
      >
        <div className="flex items-center gap-2.5">
          {starting ? (
            <Loader2 size={18} className="animate-spin text-amber-500" />
          ) : (
            <span className="relative flex size-2.5">
              <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-red-500 opacity-75" />
              <span className="relative inline-flex size-2.5 rounded-full bg-red-500" />
            </span>
          )}
          <div>
            <p className="text-sm font-semibold text-foreground">
              {starting ? "Connecting to platforms…" : "You're live"}
            </p>
            <p className="text-xs text-fg-subtle">
              {starting
                ? "This usually takes 5 to 15 seconds."
                : `On ${activeCount} destination${activeCount === 1 ? "" : "s"}`}
            </p>
          </div>
        </div>
        {!starting && (
          <span className="font-mono text-lg tabular-nums text-foreground">
            {formatElapsed(stream.startedAt, now)}
          </span>
        )}
      </div>

      {/* Destinations */}
      <div>
        <SectionTitle>Destinations</SectionTitle>
        <ul className="flex flex-col gap-1.5">
          {visibleTargets.map((t) => {
            const status = TARGET_STATUS[t.status];
            const removing =
              retrying !== t.destinationId &&
              change.isPending &&
              change.variables?.remove?.includes(t.destinationId);
            return (
              <li
                key={t.destinationId}
                className="flex items-center gap-3 rounded-xl border border-border bg-background px-3 py-2.5"
              >
                <PlatformIcon platform={t.platform} size={18} />
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-medium text-foreground">{t.name}</p>
                  <p className="flex items-center gap-1.5 text-[0.7rem] text-fg-subtle">
                    <span className={cn("size-1.5 rounded-full", starting ? "bg-amber-500" : status.dot)} />
                    {starting ? "Connecting" : status.label}
                  </p>
                  {t.error && (
                    <p className="mt-0.5 line-clamp-2 text-[0.7rem] text-red-500" title={t.error}>
                      {t.error}
                    </p>
                  )}
                </div>
                {t.status === "FAILED" && (
                  <button
                    type="button"
                    disabled={change.isPending || starting}
                    onClick={() => void retry(t.destinationId, t.name)}
                    className="flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded-md bg-muted px-2 text-xs font-medium text-foreground transition-opacity hover:opacity-80 disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    <RefreshCw size={12} className={cn(retrying === t.destinationId && "animate-spin")} />
                    Retry
                  </button>
                )}
                {/* Dropping the only destination would stream to nowhere: end instead. */}
                {(activeCount > 1 || t.status === "FAILED") && (
                  <button
                    type="button"
                    disabled={change.isPending || starting}
                    onClick={() => change.mutate({ remove: [t.destinationId] }, { onError: onChangeError })}
                    aria-label={`Stop streaming to ${t.name}`}
                    title="Stop streaming here"
                    className="flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-danger/10 hover:text-danger disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    {removing ? <Loader2 size={14} className="animate-spin" /> : <X size={15} />}
                  </button>
                )}
              </li>
            );
          })}
        </ul>

        {available.length > 0 && (
          <div className="mt-3">
            <p className="mb-1.5 text-xs text-fg-subtle">Add while live</p>
            <ul className="flex flex-col gap-1">
              {available.map((d) => {
                const adding = change.isPending && change.variables?.add?.includes(d.id);
                return (
                  <li key={d.id}>
                    <button
                      type="button"
                      disabled={change.isPending || starting}
                      onClick={() =>
                        change.mutate(
                          { add: [d.id] },
                          {
                            onSuccess: () => toast.success(`Now also streaming to ${d.name}.`),
                            onError: onChangeError,
                          },
                        )
                      }
                      className="flex w-full cursor-pointer items-center gap-3 rounded-lg px-3 py-2 text-left text-sm text-fg-muted transition-colors hover:bg-background hover:text-foreground disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <PlatformIcon platform={d.platform} size={16} />
                      <span className="min-w-0 flex-1 truncate">{d.name}</span>
                      {adding ? <Loader2 size={14} className="animate-spin" /> : <Plus size={15} />}
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        )}
      </div>

      {/* Layout and camera-off option: show the pending choice while saving. */}
      <div className="flex flex-col gap-2">
        <SectionTitle>Layout</SectionTitle>
        <Segmented
          label="Stream layout"
          value={(updateOptions.isPending && updateOptions.variables?.layout) || stream.layout}
          options={LAYOUTS}
          disabled={updateOptions.isPending || starting}
          onChange={(layout) =>
            updateOptions.mutate(
              { layout },
              { onError: (error) => toast.error(apiErrorMessage(error, "Couldn't change the layout."), 6000) },
            )
          }
        />
        <Switch
          checked={updateOptions.isPending ? (updateOptions.variables?.showCameraOff ?? stream.showCameraOff) : stream.showCameraOff}
          disabled={updateOptions.isPending || starting}
          onChange={(showCameraOff) =>
            updateOptions.mutate(
              { showCameraOff },
              { onError: (error) => toast.error(apiErrorMessage(error, "Couldn't change that setting."), 6000) },
            )
          }
          label={CAMERA_OFF_LABEL}
          description={CAMERA_OFF_HINT}
        />
        <p className="text-xs leading-5 text-fg-muted">
          To keep someone in the call but off the stream, open People and choose
          "Hide from stream" on their name.
        </p>
      </div>

      {/* End */}
      {confirmEnd ? (
        <div className="flex flex-col gap-2 rounded-xl bg-danger/10 p-3">
          <p className="text-xs leading-5 text-danger">
            End the stream on every destination? The call and any recording keep going.
          </p>
          <div className="flex gap-2">
            <button
              type="button"
              disabled={stop.isPending}
              onClick={() =>
                stop.mutate(undefined, {
                  onSuccess: () => {
                    setConfirmEnd(false);
                    toast.success("Stream ended.");
                  },
                  onError: (error) => toast.error(apiErrorMessage(error, "Couldn't end the stream."), 6000),
                })
              }
              className="h-8 flex-1 cursor-pointer rounded-lg bg-danger px-3 text-xs font-medium text-white transition-opacity hover:opacity-90 disabled:opacity-50"
            >
              {stop.isPending ? "Ending…" : "End stream"}
            </button>
            <button
              type="button"
              onClick={() => setConfirmEnd(false)}
              className="h-8 flex-1 cursor-pointer rounded-lg bg-muted px-3 text-xs font-medium text-foreground transition-opacity hover:opacity-80"
            >
              Keep streaming
            </button>
          </div>
        </div>
      ) : (
        <button
          type="button"
          onClick={() => setConfirmEnd(true)}
          className="h-10 cursor-pointer rounded-xl border border-danger/40 text-sm font-medium text-danger transition-colors hover:bg-danger/10"
        >
          End stream
        </button>
      )}
    </div>
  );
};

// ── Guests and other participants ─────────────────────────────────────────

const ViewerPanel = () => {
  const live = useRoomLiveState();
  const now = useNow(!!live);
  return (
    <div className="rounded-xl border border-border bg-background p-4 text-sm text-fg-muted">
      {live ? (
        <>
          <p className="font-medium text-foreground">
            This studio is live · {formatElapsed(live.startedAt, now)}
          </p>
          <p className="mt-1">Anything you say or show can be seen by the stream's viewers.</p>
        </>
      ) : (
        <p>This studio isn't being livestreamed right now. The host can go live from here.</p>
      )}
    </div>
  );
};

const StreamSidebar: React.FC<StreamSidebarProps> = ({ onClose, spaceId, isHost }) => {
  const { localParticipant } = useLocalParticipant();
  const role = localParticipant.attributes.role;
  const canManage =
    isHost ||
    role === "HOST" ||
    role === "CO_HOST" ||
    localParticipant.attributes.room_admin === "true";

  const { data: stream, isLoading, isError, refetch } = useSpaceStream(spaceId, canManage);

  return (
    <div className="flex h-full flex-col p-4">
      <div className="flex items-center justify-between">
        <h3 className="text-lg font-semibold">Livestream</h3>
        <button
          onClick={onClose}
          className="select-none cursor-pointer rounded-full border border-border bg-background p-1.5 transition-all duration-300 hover:bg-primary"
          aria-label="Close"
        >
          <X size={17} />
        </button>
      </div>

      <div className="scrollbar-thin -mr-1 mt-5 flex flex-1 flex-col overflow-y-auto pr-1">
        {canManage && spaceId && <WebinarPanel spaceId={spaceId} />}
        {!canManage || !spaceId ? (
          <ViewerPanel />
        ) : isLoading ? (
          <div className="flex flex-col gap-3">
            <div className="h-16 animate-pulse rounded-xl bg-background" />
            <div className="h-24 animate-pulse rounded-xl bg-background" />
          </div>
        ) : isError ? (
          <div className="flex items-center justify-between rounded-xl border border-border bg-background p-4 text-sm text-fg-muted">
            Couldn't load the stream status.
            <button
              type="button"
              onClick={() => void refetch()}
              className="h-8 cursor-pointer rounded-lg bg-muted px-3 text-xs font-medium text-foreground"
            >
              Retry
            </button>
          </div>
        ) : stream ? (
          <LivePanel spaceId={spaceId} stream={stream} />
        ) : (
          <GoLivePanel spaceId={spaceId} />
        )}
      </div>
    </div>
  );
};

export default StreamSidebar;
