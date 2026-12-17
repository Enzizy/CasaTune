import { useRef, useState } from "react";
import { Check, ChevronDown, Film, Loader2, Monitor, Trash2, Upload } from "lucide-react";
import VideoPlayer from "@/components/shared/VideoPlayer";
import { apiErrorMessage } from "@/hooks/useStreaming";
import useUnloadWarning from "@/hooks/useUnloadWarning";
import {
  useSetWebinarVideo,
  useUploadWebinarVideo,
  useWebinarRecordings,
  type WebinarDetail,
} from "@/hooks/useWebinars";
import { toast } from "@/lib/toast";

const MAX_BYTES = 5 * 1024 ** 3;

const formatLength = (ms: number | null) => {
  if (!ms) return "";
  const minutes = Math.round(ms / 60_000);
  return minutes < 1 ? "under a minute" : `${minutes} min`;
};

/** Pick one of the studio's finished recordings. */
const RecordingList = ({
  onPick,
  disabled,
}: {
  onPick: (outputId: string) => void;
  disabled: boolean;
}) => {
  const { data: recordings, isLoading } = useWebinarRecordings();
  if (isLoading) return <div className="h-24 animate-pulse rounded-lg bg-muted" />;
  if (!recordings?.length) {
    return (
      <p className="rounded-lg bg-muted/50 px-3 py-4 text-center text-sm text-fg-muted">
        No finished video recordings yet.
      </p>
    );
  }
  return (
    <>
      <ul className="max-h-64 overflow-y-auto rounded-lg border border-border/50">
        {recordings.map((r) => (
          <li key={r.id} className="border-b border-border/50 last:border-0">
            <button
              type="button"
              disabled={disabled}
              onClick={() => onPick(r.id)}
              className="flex w-full cursor-pointer items-center gap-3 px-3 py-2.5 text-left transition-colors hover:bg-muted/50 disabled:cursor-wait"
            >
              {r.isScreenShare ? (
                <Monitor size={16} className="shrink-0 text-fg-subtle" />
              ) : (
                <Film size={16} className="shrink-0 text-fg-subtle" />
              )}
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium text-foreground">
                  {r.title}
                </span>
                <span className="block truncate text-xs text-fg-subtle">
                  {[
                    r.isCombined
                      ? "Everyone together"
                      : r.person &&
                        (r.isScreenShare ? `${r.person}'s screen` : r.person),
                    formatLength(r.durationMs),
                    new Date(r.createdAt).toLocaleDateString(undefined, {
                      month: "short",
                      day: "numeric",
                    }),
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
              </span>
            </button>
          </li>
        ))}
      </ul>
      <p className="text-xs leading-5 text-fg-subtle">
        To show everyone in one video, open the recording in Projects and make
        the combined video there first.
      </p>
    </>
  );
};

/** The video people watch any time: upload one, or use a recording. */
const WebinarVideo = ({ webinar }: { webinar: WebinarDetail }) => {
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [progress, setProgress] = useState(0);
  const [showRecordings, setShowRecordings] = useState(false);
  const upload = useUploadWebinarVideo();
  const setVideo = useSetWebinarVideo();
  const busy = upload.isPending || setVideo.isPending;
  useUnloadWarning(upload.isPending);

  const pickFile = (file: File | undefined) => {
    if (!file) return;
    if (file.type !== "video/mp4" && file.type !== "video/webm") {
      toast.error("Use an MP4 or WebM video.");
      return;
    }
    if (file.size > MAX_BYTES) {
      toast.error("The video can be up to 5 GB.");
      return;
    }
    setProgress(0);
    upload.mutate(
      { id: webinar.id, file, onProgress: setProgress },
      {
        onSuccess: () => toast.success("Video added."),
        onError: (error) =>
          toast.error(apiErrorMessage(error, "The upload didn't finish. Try again."), 6000),
      },
    );
  };

  const choose = (outputId: string | null) =>
    setVideo.mutate(
      { id: webinar.id, outputId },
      {
        onSuccess: () => {
          setShowRecordings(false);
          toast.success(outputId ? "Video added." : "Video removed.");
        },
        onError: (error) =>
          toast.error(apiErrorMessage(error, "Couldn't change the video.")),
      },
    );

  return (
    <div className="flex flex-col gap-3">
      {webinar.hasVideo && !upload.isPending && (
        <>
          <div className="aspect-video w-full overflow-hidden rounded-lg bg-black">
            {webinar.videoUrl ? (
              <VideoPlayer src={webinar.videoUrl} />
            ) : (
              <p className="flex h-full items-center justify-center text-sm text-white/60">
                This video isn't available anymore. Choose another one.
              </p>
            )}
          </div>
          <p className="flex items-center gap-2 text-sm text-fg-muted">
            <Check size={15} className="shrink-0 text-success" />
            People who sign up can watch this any time.
          </p>
        </>
      )}

      {upload.isPending ? (
        <div className="flex flex-col gap-2 rounded-lg border border-border/50 p-4">
          <div className="flex items-center justify-between text-sm">
            <span className="text-foreground">
              {progress < 1 ? "Uploading… keep this page open" : "Finishing…"}
            </span>
            <span className="tabular-nums text-fg-muted">{Math.floor(progress * 100)}%</span>
          </div>
          <div
            role="progressbar"
            aria-label="Upload"
            aria-valuenow={Math.floor(progress * 100)}
            className="h-1.5 overflow-hidden rounded-full bg-muted"
          >
            <div
              className="h-full rounded-full bg-brand transition-[width] duration-300"
              style={{ width: `${progress * 100}%` }}
            />
          </div>
        </div>
      ) : (
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            disabled={busy}
            onClick={() => fileInputRef.current?.click()}
            className={`flex h-9 cursor-pointer items-center gap-2 rounded-lg px-3.5 text-sm font-medium transition-opacity hover:opacity-85 disabled:opacity-50 ${
              webinar.hasVideo ? "bg-muted text-foreground" : "bg-brand text-white"
            }`}
          >
            <Upload size={15} />
            {webinar.hasVideo ? "Replace" : "Upload a video"}
          </button>
          <button
            type="button"
            disabled={busy}
            aria-expanded={showRecordings}
            onClick={() => setShowRecordings((current) => !current)}
            className="flex h-9 cursor-pointer items-center gap-2 rounded-lg bg-muted px-3.5 text-sm font-medium text-foreground transition-opacity hover:opacity-85 disabled:opacity-50"
          >
            {setVideo.isPending ? (
              <Loader2 size={15} className="animate-spin" />
            ) : (
              <Film size={15} />
            )}
            Use a recording
            <ChevronDown
              size={14}
              className={`transition-transform ${showRecordings ? "rotate-180" : ""}`}
            />
          </button>
          {webinar.hasVideo && (
            <button
              type="button"
              disabled={busy}
              onClick={() => choose(null)}
              aria-label="Remove the video"
              title="Remove the video"
              className="flex size-9 cursor-pointer items-center justify-center rounded-lg text-fg-subtle transition-colors hover:bg-danger/10 hover:text-danger disabled:opacity-50"
            >
              <Trash2 size={16} />
            </button>
          )}
        </div>
      )}
      <input
        ref={fileInputRef}
        type="file"
        accept="video/mp4,video/webm"
        aria-label="Video file"
        className="hidden"
        onChange={(event) => {
          pickFile(event.target.files?.[0]);
          event.target.value = "";
        }}
      />
      {showRecordings && !upload.isPending && (
        <RecordingList onPick={choose} disabled={busy} />
      )}
    </div>
  );
};

export default WebinarVideo;
