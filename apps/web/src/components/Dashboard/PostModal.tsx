import { useEffect, useRef, useState } from "react";
import { AlignLeft, Bell, Copy, Loader2, Trash2 } from "lucide-react";
import {
  FaFacebook,
  FaInstagram,
  FaLinkedin,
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

const PLATFORM_ICONS: Record<PostPlatform, IconType> = {
  YOUTUBE: FaYoutube,
  FACEBOOK: FaFacebook,
  INSTAGRAM: FaInstagram,
  TIKTOK: FaTiktok,
  X: FaXTwitter,
  LINKEDIN: FaLinkedin,
};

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
    <ModalShell label={post ? "Social post" : "Plan a social post"} onClose={onClose}>
      {(close) => (
        <>
          <div className="px-5 pt-3">
            <input
              ref={titleInputRef}
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              maxLength={200}
              aria-label="Title"
              placeholder="What are you posting?"
              className="w-full bg-transparent text-xl font-semibold text-foreground outline-none placeholder:text-fg-faint"
            />
          </div>

          <div className="flex flex-col gap-3 px-5 pb-5 pt-4">
            <MeetingDateTimePicker value={postAt} onChange={setPostAt} />

            <div className="flex flex-wrap gap-2" role="group" aria-label="Platforms">
              {(Object.keys(POST_PLATFORMS) as PostPlatform[]).map((platform) => {
                const Icon = PLATFORM_ICONS[platform];
                const selected = platforms.includes(platform);
                return (
                  <button
                    key={platform}
                    type="button"
                    aria-pressed={selected}
                    onClick={() => togglePlatform(platform)}
                    className={`flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-colors cursor-pointer ${
                      selected
                        ? "border-brand bg-brand text-white"
                        : "border-border/50 bg-primary/40 text-fg-muted hover:border-fg-faint hover:text-foreground"
                    }`}
                  >
                    <Icon size={14} />
                    {POST_PLATFORMS[platform]}
                  </button>
                );
              })}
            </div>

            <div className="flex items-start gap-2.5 rounded-lg border border-border/50 bg-primary/40 px-3 py-2.5 transition-colors focus-within:border-fg-faint">
              <AlignLeft size={16} className="mt-0.5 shrink-0 text-fg-subtle" />
              <textarea
                value={caption}
                onChange={(e) => setCaption(e.target.value)}
                maxLength={5000}
                aria-label="Caption"
                placeholder="Caption, hashtags, links, notes"
                rows={5}
                className="max-h-[40vh] min-h-16 min-w-0 flex-1 resize-y bg-transparent text-sm leading-relaxed text-foreground outline-none placeholder:text-fg-faint"
              />
              {caption.trim() && (
                <button
                  type="button"
                  onClick={copyCaption}
                  aria-label="Copy caption"
                  title="Copy caption"
                  className="flex size-7 shrink-0 items-center justify-center rounded-md text-fg-subtle transition-colors hover:bg-muted hover:text-foreground cursor-pointer"
                >
                  <Copy size={14} />
                </button>
              )}
            </div>

            <p className="flex items-center gap-2 text-xs text-fg-subtle">
              <Bell size={13} className="shrink-0" />
              {note}
            </p>
          </div>

          <div className="flex items-center gap-2 px-5 pb-5">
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
            <button
              type="button"
              onClick={() => void save(close)}
              disabled={isPending || !canSubmit}
              aria-label={isPending ? "Saving" : undefined}
              className="ml-auto flex h-9 w-24 items-center justify-center rounded-lg bg-brand text-sm font-semibold text-white transition-colors hover:bg-brand/90 disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer"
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
