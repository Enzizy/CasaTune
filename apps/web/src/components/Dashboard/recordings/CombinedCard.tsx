import { useState } from "react";
import { FiLoader } from "react-icons/fi";
import { LuLayoutGrid } from "react-icons/lu";
import Switch from "@/components/shared/ui/switch";
import { useCreateCombined } from "@/hooks/useFinalOutputs";
import { apiErrorMessage } from "@/hooks/useStreaming";
import { toast } from "@/lib/toast";
import type { CombinedOptions, FinalOutput } from "@/types/outputTypes";
import OutputCard from "./OutputCard";

interface CombinedCardProps {
  spaceId: string;
  sessionId: string;
  /** The combined video, once someone asked for it. */
  output: FinalOutput | null;
  /** Anyone in this recording has video (otherwise it's a sound mix). */
  hasVideo: boolean;
  /** Tracks of this recording are still being finished. */
  waiting: boolean;
  selected: boolean;
  onSelect: () => void;
}

const DEFAULTS: CombinedOptions = { showNames: true, showCameraOff: false };

const Option = ({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) => (
  <div className="flex items-center justify-between gap-3 text-xs text-fg-muted">
    {label}
    <Switch checked={checked} onChange={onChange} label={label} />
  </div>
);

/** Everyone in one video: make it, watch its progress, then play or download it. */
const CombinedCard = ({
  spaceId,
  sessionId,
  output,
  hasVideo,
  waiting,
  selected,
  onSelect,
}: CombinedCardProps) => {
  const create = useCreateCombined(spaceId);
  const [changing, setChanging] = useState(false);
  const [options, setOptions] = useState<CombinedOptions>({
    ...DEFAULTS,
    ...output?.options,
  });

  const percent = output?.progress ?? null;
  const working = percent !== null;
  const ready = output?.status === "READY";
  const failed = !working && !!output?.errorMessage;
  const showForm = !working && (!ready || changing);

  const submit = () =>
    create.mutate(
      { recordingSessionId: sessionId, ...options },
      {
        onSuccess: () => setChanging(false),
        onError: (error) =>
          toast.error(apiErrorMessage(error, "Couldn't start the combined video.")),
      },
    );

  return (
    <section aria-label="Everyone together" className="bg-muted/20">
      {ready && (
        <OutputCard output={output} selected={selected} onSelect={onSelect} />
      )}

      {working && (
        <div className="flex items-center gap-3 px-3.5 py-3">
          <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-fg-muted">
            <FiLoader className="size-4 animate-spin" />
          </span>
          <div className="min-w-0 flex-1">
            <p className="flex justify-between gap-2 text-sm font-medium text-foreground">
              {ready ? "Making it again" : "Putting everyone together"}
              <span className="tabular-nums text-fg-muted">{percent}%</span>
            </p>
            <div
              role="progressbar"
              aria-valuenow={percent}
              aria-valuemin={0}
              aria-valuemax={100}
              className="mt-1.5 h-1 overflow-hidden rounded-full bg-muted"
            >
              <div
                className="h-full rounded-full bg-brand transition-[width] duration-500"
                style={{ width: `${percent}%` }}
              />
            </div>
            <p className="mt-1.5 text-xs leading-5 text-fg-subtle">
              This can take about as long as the recording. You can leave this
              page. It pauses during livestreams.
            </p>
          </div>
        </div>
      )}

      {showForm && (
        <div className="space-y-3 px-3.5 py-3">
          {!ready && (
            <div className="flex items-start gap-3">
              <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-fg-muted">
                <LuLayoutGrid className="size-4" />
              </span>
              <div className="min-w-0">
                <p className="text-sm font-medium text-foreground">
                  {hasVideo ? "Everyone in one video" : "Everyone in one file"}
                </p>
                <p className="mt-0.5 text-xs leading-5 text-fg-subtle">
                  {hasVideo
                    ? "All cameras side by side, shared screens large, and everyone's sound mixed."
                    : "Everyone's microphones mixed and in time."}
                </p>
              </div>
            </div>
          )}
          {hasVideo && (
            <div className="space-y-2">
              <Option
                label="Show names"
                checked={options.showNames}
                onChange={(showNames) => setOptions((o) => ({ ...o, showNames }))}
              />
              <Option
                label="Show people with their camera off"
                checked={options.showCameraOff}
                onChange={(showCameraOff) =>
                  setOptions((o) => ({ ...o, showCameraOff }))
                }
              />
            </div>
          )}
          {failed && (
            <p role="alert" className="text-xs leading-5 text-danger">
              Combining the recording didn't work. Try again.
            </p>
          )}
          <div className="flex gap-2">
            <button
              type="button"
              disabled={waiting || create.isPending}
              onClick={submit}
              className="h-8 flex-1 cursor-pointer rounded-lg bg-brand px-3 text-xs font-semibold text-white transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-50"
            >
              {waiting
                ? "Waiting for all tracks to finish"
                : ready
                  ? "Make it again"
                  : hasVideo
                    ? "Make the video"
                    : "Make the file"}
            </button>
            {ready && (
              <button
                type="button"
                onClick={() => setChanging(false)}
                className="h-8 cursor-pointer rounded-lg bg-muted px-3 text-xs font-medium text-foreground transition-opacity hover:opacity-80"
              >
                Cancel
              </button>
            )}
          </div>
        </div>
      )}

      {ready && !working && !changing && (
        <div className="px-3.5 pb-2.5">
          {failed && (
            <p role="alert" className="mb-1 text-xs leading-5 text-danger">
              Making it again didn't work. This is the earlier one.
            </p>
          )}
          <button
            type="button"
            onClick={() => setChanging(true)}
            className="cursor-pointer text-xs font-medium text-fg-muted underline-offset-2 hover:text-foreground hover:underline"
          >
            {hasVideo ? "Change options or make it again" : "Make it again"}
          </button>
        </div>
      )}
    </section>
  );
};

export default CombinedCard;
