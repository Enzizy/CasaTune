import { useEffect, useRef, useState } from "react";
import { Bell, Check, Copy, Loader2, Trash2 } from "lucide-react";
import {
  FaFacebookF,
  FaInstagram,
  FaLinkedinIn,
  FaTiktok,
  FaXTwitter,
  FaYoutube,
} from "react-icons/fa6";
import type { IconType } from "react-icons";
import {
  POST_PLATFORMS,
  useCreatePost,
  useUpdatePost,
  type PlannedPost,
  type PostPlatform,
} from "@/hooks/usePosts";
import { apiErrorMessage } from "@/hooks/useStreaming";
import { defaultStartOn } from "@/lib/scheduleTime";
import { useSession } from "@/lib/session";
import { toast } from "@/lib/toast";
import MeetingDateTimePicker from "./MeetingDateTimePicker";
import ModalShell from "./ModalShell";

// In the order they're shown, with each platform's own colour.
const PLATFORM_LOOKS: { id: PostPlatform; Icon: IconType; color: string }[] = [
  { id: "YOUTUBE", Icon: FaYoutube, color: "bg-[#ff0000]" },
  { id: "FACEBOOK", Icon: FaFacebookF, color: "bg-[#1877f2]" },
  {
    id: "INSTAGRAM",
    Icon: FaInstagram,
    color: "bg-linear-to-tr from-[#fdb913] via-[#e1306c] to-[#833ab4]",
  },
  { id: "TIKTOK", Icon: FaTiktok, color: "bg-black" },
  { id: "X", Icon: FaXTwitter, color: "bg-black" },
  { id: "LINKEDIN", Icon: FaLinkedinIn, color: "bg-[#0a66c2]" },
];

const FieldLabel = ({ children }: { children: React.ReactNode }) => (
  <span className="text-sm font-medium text-fg-muted">{children}</span>
);

interface PostModalProps {
  /** The post to edit; without it the dialog plans a new one. */
  post?: PlannedPost;
  /** Day picked on the calendar, for a new post. */
  day?: Date;
  onClose: () => void;
  onDelete: (post: PlannedPost) => void;
}

/** Mounted while open, so every opening starts from its props. */
const PostModal = ({ post, day, onClose, onDelete }: PostModalProps) => {
  const [title, setTitle] = useState(post?.title ?? "");
  const [caption, setCaption] = useState(post?.caption ?? "");
  const [platforms, setPlatforms] = useState<PostPlatform[]>(
    post?.platforms ?? [],
  );
  const [postAt, setPostAt] = useState<Date>(() =>
    post ? new Date(post.postAt) : defaultStartOn(day),
  );
  const titleInputRef = useRef<HTMLInputElement>(null);
  const createPost = useCreatePost();
  const updatePost = useUpdatePost();
  const isPending = createPost.isPending || updatePost.isPending;
  const { emailInvites: canEmail } = useSession();

  useEffect(() => {
    if (!post) titleInputRef.current?.focus();
  }, [post]);

  const timeChanged = !post || postAt.getTime() !== Date.parse(post.postAt);
  const canSubmit =
    title.trim().length > 0 &&
    platforms.length > 0 &&
    // An old post can still be edited, just not moved to the past.
    (!timeChanged || postAt.getTime() > Date.now());

  const note = post?.postedAt
    ? "You marked this as posted."
    : post?.remindedAt && !timeChanged
      ? "We emailed you a reminder. You post it yourself."
      : canEmail && postAt.getTime() > Date.now()
        ? "We'll email you when it's time. You post it yourself."
        : "This is a plan on your calendar. You post it yourself.";

  const togglePlatform = (platform: PostPlatform) =>
    setPlatforms((current) =>
      current.includes(platform)
        ? current.filter((p) => p !== platform)
        : [...current, platform],
    );

  const save = async (close: () => void) => {
    const input = { title: title.trim(), caption: caption.trim(), platforms };
    try {
      if (post) {
        await updatePost.mutateAsync({
          id: post.id,
          ...input,
          ...(timeChanged && { postAt: postAt.toISOString() }),
        });
        toast.success("Post saved.");
      } else {
        await createPost.mutateAsync({ ...input, postAt: postAt.toISOString() });
        toast.success("Post planned.");
      }
      close();
    } catch (error) {
      // Stays open so nothing typed is lost.
      toast.error(apiErrorMessage(error, "Couldn't save the post."));
    }
  };

  const togglePosted = async (close: () => void) => {
    if (!post) return;
    try {
      await updatePost.mutateAsync({ id: post.id, posted: !post.postedAt });
      toast.success(post.postedAt ? "Marked as not posted." : "Marked as posted.");
      close();
    } catch (error) {
      toast.error(apiErrorMessage(error, "Couldn't update the post."));
    }
  };

  const copyCaption = () =>
    void navigator.clipboard.writeText(caption).then(
      () => toast.success("Caption copied."),
      () => toast.error("Couldn't copy the caption."),
    );

  return (
    <ModalShell
      variant="side"
      label={post ? "Edit post" : "Create post"}
      onClose={onClose}
    >
      {(close) => (
        <>
          <div className="flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto px-5 pb-6 pt-1 sm:px-7">
            <div className="flex flex-col gap-3">
              <FieldLabel>Platforms</FieldLabel>
              <div
                className="grid grid-cols-3 gap-y-4 sm:grid-cols-6"
                role="group"
                aria-label="Platforms"
              >
                {PLATFORM_LOOKS.map(({ id, Icon, color }) => {
                  const selected = platforms.includes(id);
                  return (
                    <button
                      key={id}
                      type="button"
                      aria-pressed={selected}
                      onClick={() => togglePlatform(id)}
                      className="group flex flex-col items-center gap-2 cursor-pointer"
                    >
                      <span
                        className={`relative flex size-12 items-center justify-center rounded-full text-white ring-offset-2 ring-offset-[#f9f9fb] transition dark:ring-offset-[#0f0f11] ${color} ${
                          selected
                            ? "ring-2 ring-brand"
                            : "ring-1 ring-border/60 ring-offset-0 group-hover:brightness-110"
                        }`}
                      >
                        <Icon size={22} />
                        {selected && (
                          <span className="absolute -right-1 -top-1 flex size-5 items-center justify-center rounded-full bg-brand text-white">
                            <Check size={12} strokeWidth={3} />
                          </span>
                        )}
                      </span>
                      <span
                        className={`text-xs ${selected ? "font-medium text-foreground" : "text-fg-muted"}`}
                      >
                        {POST_PLATFORMS[id]}
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>

            <label className="flex flex-col gap-2">
              <FieldLabel>Title</FieldLabel>
              <input
                ref={titleInputRef}
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                maxLength={200}
                placeholder="What are you posting?"
                className="h-10 w-full rounded-lg border border-border/50 bg-primary/40 px-3 text-sm text-foreground outline-none transition-colors placeholder:text-fg-faint focus:border-fg-faint"
              />
            </label>

            <div className="flex flex-col gap-2">
              <FieldLabel>When</FieldLabel>
              <MeetingDateTimePicker value={postAt} onChange={setPostAt} />
            </div>

            <div className="flex min-h-56 flex-1 flex-col gap-2">
              <div className="flex h-7 items-center justify-between">
                <FieldLabel>Caption</FieldLabel>
                {caption.trim() && (
                  <button
                    type="button"
                    onClick={copyCaption}
                    className="flex h-7 items-center gap-1.5 rounded-md px-2 text-xs font-medium text-fg-muted transition-colors hover:bg-muted hover:text-foreground cursor-pointer"
                  >
                    <Copy size={13} />
                    Copy
                  </button>
                )}
              </div>
              <textarea
                value={caption}
                onChange={(e) => setCaption(e.target.value)}
                maxLength={5000}
                aria-label="Caption"
                placeholder="Caption, hashtags, links, notes"
                className="w-full flex-1 resize-none rounded-lg border border-border/50 bg-primary/40 px-3 py-2.5 text-sm leading-relaxed text-foreground outline-none transition-colors placeholder:text-fg-faint focus:border-fg-faint"
              />
            </div>

            <p className="flex items-center gap-2 text-xs text-fg-subtle">
              <Bell size={13} className="shrink-0" />
              {note}
            </p>
          </div>

          <div className="flex shrink-0 items-center gap-2 border-t border-border/50 px-5 py-4 sm:px-7">
            {post && (
              <>
                <button
                  type="button"
                  onClick={() => {
                    close();
                    onDelete(post);
                  }}
                  aria-label="Delete post"
                  title="Delete post"
                  className="flex size-9 items-center justify-center rounded-lg text-fg-subtle transition-colors hover:bg-danger/10 hover:text-danger cursor-pointer"
                >
                  <Trash2 size={16} />
                </button>
                <button
                  type="button"
                  onClick={() => void togglePosted(close)}
                  disabled={isPending}
                  className="h-9 rounded-lg bg-muted px-3.5 text-sm font-medium text-foreground transition-opacity hover:opacity-80 disabled:opacity-50 cursor-pointer"
                >
                  {post.postedAt ? "Mark as not posted" : "Mark as posted"}
                </button>
              </>
            )}
            {!post && (
              <button
                type="button"
                onClick={close}
                className="ml-auto h-9 rounded-lg bg-muted px-3.5 text-sm font-medium text-foreground transition-opacity hover:opacity-80 cursor-pointer"
              >
                Cancel
              </button>
            )}
            <button
              type="button"
              onClick={() => void save(close)}
              disabled={isPending || !canSubmit}
              aria-label={isPending ? "Saving" : undefined}
              className={`flex h-9 w-24 items-center justify-center rounded-lg bg-brand text-sm font-semibold text-white transition-colors hover:bg-brand/90 disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer ${post ? "ml-auto" : ""}`}
            >
              {isPending ? (
                <Loader2 size={16} className="animate-spin" />
              ) : post ? (
                "Save"
              ) : (
                "Plan post"
              )}
            </button>
          </div>
        </>
      )}
    </ModalShell>
  );
};

export default PostModal;
