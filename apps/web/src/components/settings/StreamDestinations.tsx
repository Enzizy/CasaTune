/**
 * Settings → Livestreaming: the places a show can be streamed to.
 *
 * Stream keys are write-only. They go to the server, get encrypted, and only
 * the last four characters ever come back. Editing a destination keeps its
 * key unless a new one is typed.
 */

import { ArrowUpRight, Eye, EyeOff, Pencil, Plus, Trash2 } from "lucide-react";
import { useState, type FormEvent } from "react";

import PlatformIcon from "@/components/streaming/PlatformIcon";
import {
  PLATFORMS,
  apiErrorMessage,
  useCreateDestination,
  useDeleteDestination,
  useStreamDestinations,
  useUpdateDestination,
  type StreamDestination,
  type StreamPlatform,
} from "@/hooks/useStreaming";
import { toast } from "@/lib/toast";
import { cn } from "@/lib/utils";

const PLATFORM_ORDER: StreamPlatform[] = ["YOUTUBE", "FACEBOOK", "TWITCH", "CUSTOM"];

const INPUT_CLASS =
  "h-9 rounded-lg border border-border/50 bg-background px-3 text-sm text-foreground outline-none transition-colors placeholder:text-fg-faint focus:border-fg-faint";
const PRIMARY_BUTTON =
  "h-9 cursor-pointer rounded-lg bg-brand px-4 text-sm font-medium text-white transition-opacity hover:opacity-90 disabled:opacity-50";
const SECONDARY_BUTTON =
  "h-9 cursor-pointer rounded-lg bg-muted px-4 text-sm font-medium text-foreground transition-opacity hover:opacity-80";

const hostOf = (url: string) => {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
};

const KeyInput = ({
  value,
  onChange,
  placeholder,
  required,
}: {
  value: string;
  onChange: (value: string) => void;
  placeholder: string;
  required?: boolean;
}) => {
  const [visible, setVisible] = useState(false);
  return (
    <div className="relative">
      <input
        type={visible ? "text" : "password"}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        placeholder={placeholder}
        required={required}
        autoComplete="off"
        spellCheck={false}
        className={cn(INPUT_CLASS, "w-full pr-10 font-mono")}
      />
      <button
        type="button"
        onClick={() => setVisible((v) => !v)}
        aria-label={visible ? "Hide stream key" : "Show stream key"}
        className="absolute right-1 top-1 flex size-7 cursor-pointer items-center justify-center rounded-md text-fg-subtle transition-colors hover:bg-muted hover:text-foreground"
      >
        {visible ? <EyeOff size={15} /> : <Eye size={15} />}
      </button>
    </div>
  );
};

/** Add (no `existing`) or edit (`existing`) one destination. */
const DestinationForm = ({
  existing,
  onDone,
}: {
  existing?: StreamDestination;
  onDone: () => void;
}) => {
  const create = useCreateDestination();
  const update = useUpdateDestination();
  const [platform, setPlatform] = useState<StreamPlatform>(existing?.platform ?? "YOUTUBE");
  const [name, setName] = useState(existing?.name ?? "");
  const [ingestUrl, setIngestUrl] = useState(existing?.ingestUrl ?? "");
  const [streamKey, setStreamKey] = useState("");
  // Preset platforms hide the server URL unless someone needs a backup ingest.
  const [showServer, setShowServer] = useState(
    existing ? existing.ingestUrl !== PLATFORMS[existing.platform].defaultIngest : false,
  );

  const info = PLATFORMS[platform];
  const needsServer = platform === "CUSTOM" || showServer;
  const pending = create.isPending || update.isPending;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const trimmedUrl = ingestUrl.trim();
    if (existing) {
      update.mutate(
        {
          id: existing.id,
          name: name.trim() || undefined,
          ingestUrl: needsServer && trimmedUrl ? trimmedUrl : undefined,
          streamKey: streamKey.trim() || undefined,
        },
        {
          onSuccess: () => {
            toast.success("Destination updated.");
            onDone();
          },
          onError: (error) => toast.error(apiErrorMessage(error, "Couldn't update the destination."), 6000),
        },
      );
      return;
    }
    create.mutate(
      {
        platform,
        name: name.trim() || undefined,
        ingestUrl: needsServer && trimmedUrl ? trimmedUrl : undefined,
        streamKey: streamKey.trim(),
      },
      {
        onSuccess: () => {
          toast.success(`${info.label} destination saved.`);
          onDone();
        },
        onError: (error) => toast.error(apiErrorMessage(error, "Couldn't save the destination."), 6000),
      },
    );
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-4 rounded-xl border border-border/50 bg-primary p-4">
      {!existing && (
        <div className="flex flex-col gap-1.5">
          <span className="text-xs font-medium text-fg-muted">Platform</span>
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
            {PLATFORM_ORDER.map((id) => (
              <button
                key={id}
                type="button"
                onClick={() => {
                  setPlatform(id);
                  setShowServer(false);
                  setIngestUrl("");
                }}
                aria-pressed={platform === id}
                className={cn(
                  "flex h-11 min-w-0 cursor-pointer items-center gap-2 rounded-lg border bg-background px-3 text-sm font-medium transition-colors",
                  platform === id
                    ? "border-brand ring-1 ring-brand"
                    : "border-border/50 hover:border-fg-faint",
                )}
              >
                <PlatformIcon platform={id} size={18} />
                <span className="truncate">{PLATFORMS[id].label}</span>
              </button>
            ))}
          </div>
        </div>
      )}

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <label className="flex flex-col gap-1.5">
          <span className="text-xs font-medium text-fg-muted">Name</span>
          <input
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={`e.g. ${info.label} – Main channel`}
            maxLength={80}
            className={INPUT_CLASS}
          />
        </label>

        <label className="flex flex-col gap-1.5">
          <span className="text-xs font-medium text-fg-muted">Stream key</span>
          <KeyInput
            value={streamKey}
            onChange={setStreamKey}
            required={!existing}
            placeholder={existing ? `Leave blank to keep ${existing.streamKeyHint}` : "Paste your stream key"}
          />
        </label>

        {needsServer && (
          <label className="flex flex-col gap-1.5 sm:col-span-2">
            <span className="text-xs font-medium text-fg-muted">Server URL</span>
            <input
              value={ingestUrl}
              onChange={(event) => setIngestUrl(event.target.value)}
              placeholder={info.defaultIngest ?? "rtmp://live.example.com/app"}
              required={platform === "CUSTOM" && !existing}
              autoComplete="off"
              spellCheck={false}
              className={cn(INPUT_CLASS, "font-mono")}
            />
          </label>
        )}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-background/60 px-3 py-2 text-xs leading-5 text-fg-subtle">
        <span>Where to find it: {info.keyHelp}</span>
        {info.keyUrl && (
          <a
            href={info.keyUrl}
            target="_blank"
            rel="noreferrer"
            className="inline-flex items-center gap-0.5 font-medium text-foreground hover:underline"
          >
            Open {info.label}
            <ArrowUpRight size={12} />
          </a>
        )}
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <button type="submit" disabled={pending} className={PRIMARY_BUTTON}>
          {pending ? "Saving…" : existing ? "Save changes" : "Save destination"}
        </button>
        <button type="button" onClick={onDone} className={SECONDARY_BUTTON}>
          Cancel
        </button>
        {platform !== "CUSTOM" && !showServer && (
          <button
            type="button"
            onClick={() => {
              setShowServer(true);
              setIngestUrl(existing?.ingestUrl ?? info.defaultIngest ?? "");
            }}
            className="ml-auto cursor-pointer text-xs text-fg-subtle hover:text-foreground"
          >
            Use a different server URL
          </button>
        )}
      </div>
    </form>
  );
};

const DestinationRow = ({ destination }: { destination: StreamDestination }) => {
  const remove = useDeleteDestination();
  const [editing, setEditing] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);

  if (editing) {
    return <DestinationForm existing={destination} onDone={() => setEditing(false)} />;
  }

  return (
    <li className="flex flex-col gap-3 rounded-xl border border-border/50 bg-primary p-4">
      <div className="flex items-center gap-3">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-background">
          <PlatformIcon platform={destination.platform} size={18} />
        </span>
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-medium text-foreground">{destination.name}</p>
          <p className="truncate text-xs text-fg-subtle">
            {PLATFORMS[destination.platform].label} · {hostOf(destination.ingestUrl)} · key{" "}
            <span className="font-mono">{destination.streamKeyHint}</span>
          </p>
        </div>
        {!confirmDelete && (
          <div className="flex shrink-0 gap-1">
            <button
              type="button"
              onClick={() => setEditing(true)}
              aria-label={`Edit ${destination.name}`}
              title="Edit"
              className="flex size-8 cursor-pointer items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-muted hover:text-foreground"
            >
              <Pencil size={15} />
            </button>
            <button
              type="button"
              onClick={() => setConfirmDelete(true)}
              aria-label={`Delete ${destination.name}`}
              title="Delete"
              className="flex size-8 cursor-pointer items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-danger/10 hover:text-danger"
            >
              <Trash2 size={15} />
            </button>
          </div>
        )}
      </div>
      {confirmDelete && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-danger/10 p-3">
          <p className="text-xs leading-5 text-danger">
            Delete “{destination.name}”? Its saved stream key is deleted too.
          </p>
          <div className="flex gap-2">
            <button
              type="button"
              disabled={remove.isPending}
              onClick={() =>
                remove.mutate(destination.id, {
                  onSuccess: () => toast.success("Destination deleted."),
                  onError: (error) => {
                    setConfirmDelete(false);
                    toast.error(apiErrorMessage(error, "Couldn't delete the destination."), 6000);
                  },
                })
              }
              className="h-8 cursor-pointer rounded-lg bg-danger px-3 text-xs font-medium text-white transition-opacity hover:opacity-90 disabled:opacity-50"
            >
              {remove.isPending ? "Deleting…" : "Delete"}
            </button>
            <button
              type="button"
              onClick={() => setConfirmDelete(false)}
              className="h-8 cursor-pointer rounded-lg bg-muted px-3 text-xs font-medium text-foreground transition-opacity hover:opacity-80"
            >
              Cancel
            </button>
          </div>
        </div>
      )}
    </li>
  );
};

const StreamDestinations = () => {
  const { data: destinations, isLoading, isError, refetch } = useStreamDestinations();
  const [adding, setAdding] = useState(false);

  return (
    <div className="flex flex-col gap-4">
      {isLoading ? (
        <div className="h-20 animate-pulse rounded-xl bg-muted" />
      ) : isError ? (
        <div className="flex items-center justify-between rounded-xl border border-border/50 bg-primary p-4 text-sm text-fg-muted">
          Couldn't load your destinations.
          <button type="button" onClick={() => void refetch()} className={SECONDARY_BUTTON}>
            Retry
          </button>
        </div>
      ) : (
        <>
          {destinations && destinations.length > 0 && (
            <ul className="flex flex-col gap-2">
              {destinations.map((d) => (
                <DestinationRow key={d.id} destination={d} />
              ))}
            </ul>
          )}

          {adding ? (
            <DestinationForm onDone={() => setAdding(false)} />
          ) : destinations && destinations.length === 0 ? (
            <div className="flex flex-col items-center gap-3 rounded-xl border border-dashed border-border p-8 text-center">
              <div className="flex gap-2">
                {PLATFORM_ORDER.map((p) => (
                  <PlatformIcon key={p} platform={p} size={20} />
                ))}
              </div>
              <div>
                <p className="text-sm font-medium text-foreground">No destinations yet</p>
                <p className="mt-0.5 text-xs text-fg-subtle">
                  Add a YouTube, Facebook, Twitch or RTMP destination, then go live from any studio.
                </p>
              </div>
              <button type="button" onClick={() => setAdding(true)} className={cn(PRIMARY_BUTTON, "flex items-center gap-1.5")}>
                <Plus size={15} />
                Add destination
              </button>
            </div>
          ) : (
            <button
              type="button"
              onClick={() => setAdding(true)}
              className="flex h-10 cursor-pointer items-center justify-center gap-1.5 rounded-xl border border-dashed border-border text-sm font-medium text-fg-muted transition-colors hover:border-fg-faint hover:text-foreground"
            >
              <Plus size={15} />
              Add destination
            </button>
          )}
        </>
      )}
    </div>
  );
};

export default StreamDestinations;
