import { useEffect, useRef, useState } from "react";
import { Loader2 } from "lucide-react";
import MeetingDateTimePicker from "@/components/Dashboard/MeetingDateTimePicker";
import ModalShell from "@/components/Dashboard/ModalShell";
import { apiErrorMessage } from "@/hooks/useStreaming";
import {
  useCreateWebinar,
  useUpdateWebinar,
  type Webinar,
  type WebinarKind,
} from "@/hooks/useWebinars";
import { defaultStartOn } from "@/lib/scheduleTime";
import { useSession } from "@/lib/session";
import { toast } from "@/lib/toast";

const FieldLabel = ({ children }: { children: React.ReactNode }) => (
  <span className="text-sm font-medium text-fg-muted">{children}</span>
);

interface WebinarModalProps {
  kind: WebinarKind;
  /** The webinar to edit; without it the panel makes a new one. */
  webinar?: Webinar;
  onClose: () => void;
  onCreated?: (webinar: Webinar) => void;
}

/** Mounted while open, so every opening starts from its props. */
const WebinarModal = ({ kind, webinar, onClose, onCreated }: WebinarModalProps) => {
  const [title, setTitle] = useState(webinar?.title ?? "");
  const [description, setDescription] = useState(webinar?.description ?? "");
  const [startsAt, setStartsAt] = useState<Date>(() =>
    webinar?.startsAt ? new Date(webinar.startsAt) : defaultStartOn(),
  );
  const [minutes, setMinutes] = useState(webinar?.durationMinutes ?? 60);
  const titleInputRef = useRef<HTMLInputElement>(null);
  const create = useCreateWebinar();
  const update = useUpdateWebinar();
  const isPending = create.isPending || update.isPending;
  const { emailInvites: canEmail } = useSession();

  useEffect(() => {
    if (!webinar) titleInputRef.current?.focus();
  }, [webinar]);

  // Once it has started, its time is history.
  const hasTime = kind === "LIVE" && (!webinar || webinar.state === "UPCOMING");
  const moved =
    hasTime &&
    (!webinar?.startsAt || startsAt.getTime() !== Date.parse(webinar.startsAt));
  const canSubmit =
    title.trim().length > 0 && (!moved || startsAt.getTime() > Date.now());

  const save = async (close: () => void) => {
    const input = {
      title: title.trim(),
      description: description.trim(),
      ...(hasTime && { durationMinutes: minutes }),
      ...(moved && { startsAt: startsAt.toISOString() }),
    };
    try {
      if (webinar) {
        await update.mutateAsync({ id: webinar.id, ...input });
        toast.success("Webinar saved.");
      } else {
        onCreated?.(await create.mutateAsync({ ...input, kind }));
      }
      close();
    } catch (error) {
      // Stays open so nothing typed is lost.
      toast.error(apiErrorMessage(error, "Couldn't save the webinar."));
    }
  };

  const label = webinar
    ? "Edit webinar"
    : kind === "LIVE"
      ? "Schedule a live webinar"
      : "Create an on-demand webinar";

  return (
    <ModalShell variant="side" label={label} onClose={onClose}>
      {(close) => (
        <>
          <div className="flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto px-5 pb-6 pt-1 sm:px-7">
            <label className="flex flex-col gap-2">
              <FieldLabel>Title</FieldLabel>
              <input
                ref={titleInputRef}
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                maxLength={200}
                placeholder="What is it about?"
                className="h-10 w-full rounded-lg border border-border/50 bg-primary/40 px-3 text-sm text-foreground outline-none transition-colors placeholder:text-fg-faint focus:border-fg-faint"
              />
            </label>

            {hasTime && (
              <div className="flex flex-col gap-2">
                <FieldLabel>When</FieldLabel>
                <MeetingDateTimePicker
                  value={startsAt}
                  durationMinutes={minutes}
                  onChange={(start, duration) => {
                    setStartsAt(start);
                    setMinutes(duration);
                  }}
                />
                {webinar && moved && webinar.registered > 0 && canEmail && (
                  <p className="text-xs text-fg-subtle">
                    {webinar.registered === 1
                      ? "The person who signed up gets an email with the new time."
                      : `All ${webinar.registered} people who signed up get an email with the new time.`}
                  </p>
                )}
              </div>
            )}

            <div className="flex min-h-56 flex-1 flex-col gap-2">
              <FieldLabel>Description</FieldLabel>
              <textarea
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                maxLength={5000}
                aria-label="Description"
                placeholder="What people will learn, and who is speaking"
                className="w-full flex-1 resize-none rounded-lg border border-border/50 bg-primary/40 px-3 py-2.5 text-sm leading-relaxed text-foreground outline-none transition-colors placeholder:text-fg-faint focus:border-fg-faint"
              />
            </div>

            <p className="text-xs leading-5 text-fg-subtle">
              {kind === "LIVE"
                ? "The title, time and description are on the public sign-up page. You run the webinar from its own studio session."
                : "The title and description are on the public sign-up page. You add the video next."}
            </p>
          </div>

          <div className="flex shrink-0 items-center justify-end gap-2 border-t border-border/50 px-5 py-4 sm:px-7">
            <button
              type="button"
              onClick={close}
              className="h-9 rounded-lg bg-muted px-3.5 text-sm font-medium text-foreground transition-opacity hover:opacity-80 cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="button"
              onClick={() => void save(close)}
              disabled={isPending || !canSubmit}
              aria-label={isPending ? "Saving" : undefined}
              className="flex h-9 w-24 items-center justify-center rounded-lg bg-brand text-sm font-semibold text-white transition-colors hover:bg-brand/90 disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer"
            >
              {isPending ? (
                <Loader2 size={16} className="animate-spin" />
              ) : webinar ? (
                "Save"
              ) : kind === "LIVE" ? (
                "Schedule"
              ) : (
                "Create"
              )}
            </button>
          </div>
        </>
      )}
    </ModalShell>
  );
};

export default WebinarModal;
