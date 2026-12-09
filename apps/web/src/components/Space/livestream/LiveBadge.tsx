import { formatElapsed, useRoomLiveState } from "@/hooks/useStreaming";
import { useNow } from "@/hooks/useNow";
import { cn } from "@/lib/utils";

/**
 * "LIVE 12:05" pill shown to everyone in the studio while the show is being
 * streamed. Reads LiveKit room metadata, so guests see it too.
 */
const LiveBadge = ({ className }: { className?: string }) => {
  const live = useRoomLiveState();
  const now = useNow(!!live);
  if (!live) return null;

  return (
    <div
      role="status"
      aria-label={`Live for ${formatElapsed(live.startedAt, now)}`}
      title="This studio is being livestreamed"
      className={cn(
        "flex items-center gap-1.5 rounded-md bg-red-600 px-2 py-1 text-xs font-semibold uppercase tracking-wide text-white",
        className,
      )}
    >
      <span className="relative flex size-1.5">
        <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-white opacity-75" />
        <span className="relative inline-flex size-1.5 rounded-full bg-white" />
      </span>
      Live
      <span className="font-normal tabular-nums normal-case">
        {formatElapsed(live.startedAt, now)}
      </span>
    </div>
  );
};

export default LiveBadge;
