import { useState } from "react";
import { Copy, Loader2, Presentation } from "lucide-react";
import { useNow } from "@/hooks/useNow";
import { apiErrorMessage, formatElapsed, LAYOUTS } from "@/hooks/useStreaming";
import {
  formatWebinarTime,
  useEndWebinar,
  useSpaceWebinar,
  useStartWebinar,
  useUpdateWebinar,
} from "@/hooks/useWebinars";
import { toast } from "@/lib/toast";
import { cn } from "@/lib/utils";

/** Start, watch over and end the webinar this session was made for. Shows
 *  nothing in an ordinary session. */
const WebinarPanel = ({ spaceId }: { spaceId: string }) => {
  const { data: webinar } = useSpaceWebinar(spaceId);
  const start = useStartWebinar();
  const end = useEndWebinar();
  const update = useUpdateWebinar();
  const [confirmEnd, setConfirmEnd] = useState(false);
  const isLive = webinar?.state === "LIVE";
  const now = useNow(isLive);
  if (!webinar) return null;

  const ended = !!webinar.endedAt;
  const layout = (update.isPending && update.variables?.layout) || webinar.layout;

  const onError = (fallback: string) => (error: unknown) =>
    toast.error(apiErrorMessage(error, fallback), 6000);

  const copyLink = () =>
    void navigator.clipboard.writeText(webinar.url).then(
      () => toast.success("Webinar link copied."),
      () => toast.error("Couldn't copy the link."),
    );

  return (
    <section
      aria-label="Webinar"
      className={cn(
        "mb-6 flex flex-col gap-3 rounded-xl border p-4",
        isLive ? "border-red-500/30 bg-red-500/10" : "border-border bg-background",
      )}
    >
      <div className="flex items-start gap-3">
        <Presentation size={18} className="mt-0.5 shrink-0 text-fg-muted" />
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-semibold text-foreground">
            {isLive ? "Your webinar is live" : webinar.title}
          </p>
          <p className="text-xs text-fg-subtle">
            {isLive
              ? `${webinar.watching} watching · ${webinar.registered} signed up`
              : ended
                ? `Webinar ended · ${webinar.attended} watched`
                : `${webinar.startsAt ? formatWebinarTime(webinar.startsAt) : ""} · ${webinar.registered} signed up`}
          </p>
        </div>
        {isLive && webinar.liveAt && (
          <span className="font-mono text-sm tabular-nums text-foreground">
            {formatElapsed(webinar.liveAt, now)}
          </span>
        )}
      </div>

      {!ended && (
        <div
          role="radiogroup"
          aria-label="Webinar layout"
          className="flex gap-1 rounded-lg bg-muted p-1"
        >
          {LAYOUTS.map((option) => (
            <button
              key={option.id}
              type="button"
              role="radio"
              aria-checked={layout === option.id}
              title={option.hint}
              disabled={update.isPending}
              onClick={() =>
                update.mutate(
                  { id: webinar.id, layout: option.id },
                  { onError: onError("Couldn't change the layout.") },
                )
              }
              className={cn(
                "h-7 flex-1 cursor-pointer rounded-md text-xs font-medium transition-colors",
                layout === option.id
                  ? "bg-background text-foreground"
                  : "text-fg-muted hover:text-foreground",
              )}
            >
              {option.label}
            </button>
          ))}
        </div>
      )}

      {confirmEnd ? (
        <div className="flex flex-col gap-2">
          <p className="text-xs leading-5 text-danger">
            End it for everyone watching? You and your speakers stay in the call.
          </p>
          <div className="flex gap-2">
            <button
              type="button"
              disabled={end.isPending}
              onClick={() =>
                end.mutate(webinar.id, {
                  onSuccess: () => toast.success("Webinar ended. Viewers can't hear you anymore."),
                  onError: onError("Couldn't end the webinar."),
                  onSettled: () => setConfirmEnd(false),
                })
              }
              className="h-8 flex-1 cursor-pointer rounded-lg bg-danger px-3 text-xs font-medium text-white transition-opacity hover:opacity-90 disabled:opacity-50"
            >
              {end.isPending ? "Ending…" : "End webinar"}
            </button>
            <button
              type="button"
              onClick={() => setConfirmEnd(false)}
              className="h-8 flex-1 cursor-pointer rounded-lg bg-muted px-3 text-xs font-medium text-foreground transition-opacity hover:opacity-80"
            >
              Keep going
            </button>
          </div>
        </div>
      ) : (
        <div className="flex gap-2">
          {isLive ? (
            <button
              type="button"
              onClick={() => setConfirmEnd(true)}
              className="h-9 flex-1 cursor-pointer rounded-lg border border-danger/40 text-sm font-medium text-danger transition-colors hover:bg-danger/10"
            >
              End webinar
            </button>
          ) : (
            <button
              type="button"
              disabled={start.isPending}
              onClick={() =>
                start.mutate(webinar.id, {
                  onSuccess: () => toast.success("You're live. Viewers can see and hear the studio."),
                  onError: onError("Couldn't start the webinar."),
                })
              }
              className="flex h-9 flex-1 cursor-pointer items-center justify-center gap-2 rounded-lg bg-red-600 text-sm font-semibold text-white transition-opacity hover:opacity-90 disabled:opacity-50"
            >
              {start.isPending && <Loader2 size={15} className="animate-spin" />}
              {ended ? "Start it again" : "Start webinar"}
            </button>
          )}
          <button
            type="button"
            onClick={copyLink}
            aria-label="Copy the webinar link"
            title="Copy the webinar link"
            className="flex size-9 shrink-0 cursor-pointer items-center justify-center rounded-lg bg-muted text-fg-muted transition-colors hover:text-foreground"
          >
            <Copy size={15} />
          </button>
        </div>
      )}

      {!isLive && !ended && (
        <p className="text-xs leading-5 text-fg-subtle">
          Viewers see and hear the studio once you start. Until then this is
          private.
        </p>
      )}
    </section>
  );
};

export default WebinarPanel;
