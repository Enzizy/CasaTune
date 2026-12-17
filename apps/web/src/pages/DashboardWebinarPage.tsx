import { useState } from "react";
import {
  ArrowLeft,
  Copy,
  Download,
  ExternalLink,
  Loader2,
  Pencil,
  Trash2,
  Video,
} from "lucide-react";
import { Link, useNavigate, useParams } from "react-router-dom";
import PageTitle from "@/components/shared/PageTitle";
import CallWarningDialog from "@/components/Space/ui/CallWarningDialog";
import WebinarModal from "@/components/Dashboard/webinars/WebinarModal";
import WebinarStateBadge from "@/components/Dashboard/webinars/WebinarStateBadge";
import WebinarVideo from "@/components/Dashboard/webinars/WebinarVideo";
import { usePresence } from "@/hooks/usePresence";
import { apiErrorMessage } from "@/hooks/useStreaming";
import {
  formatWebinarTime,
  useDeleteWebinar,
  useEndWebinar,
  useWebinar,
  type WebinarDetail,
  type WebinarRegistration,
} from "@/hooks/useWebinars";
import { useSession } from "@/lib/session";
import { toast } from "@/lib/toast";

const copy = (text: string, what: string) =>
  void navigator.clipboard.writeText(text).then(
    () => toast.success(`${what} copied.`),
    () => toast.error("Couldn't copy it."),
  );

const Card = ({
  title,
  action,
  children,
}: {
  title: string;
  action?: React.ReactNode;
  children: React.ReactNode;
}) => (
  <section className="rounded-xl border border-border/50 bg-background p-5">
    <div className="mb-4 flex min-h-8 items-center justify-between gap-3">
      <h2 className="text-sm font-semibold text-foreground">{title}</h2>
      {action}
    </div>
    {children}
  </section>
);

/** A link to share, with copy and (optionally) open buttons. */
const LinkRow = ({ url, what, open }: { url: string; what: string; open?: boolean }) => (
  <div className="flex items-center gap-1 rounded-lg border border-border/50 bg-primary/40 py-1 pl-3 pr-1">
    <span className="min-w-0 flex-1 truncate text-sm text-fg-muted">
      {url.replace(/^https?:\/\//, "")}
    </span>
    {open && (
      <a
        href={url}
        target="_blank"
        rel="noreferrer"
        aria-label={`Open ${what.toLowerCase()}`}
        title="Open"
        className="flex size-8 items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-muted hover:text-foreground"
      >
        <ExternalLink size={15} />
      </a>
    )}
    <button
      type="button"
      onClick={() => copy(url, what)}
      aria-label={`Copy ${what.toLowerCase()}`}
      title="Copy"
      className="flex size-8 cursor-pointer items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-muted hover:text-foreground"
    >
      <Copy size={15} />
    </button>
  </div>
);

const StudioCard = ({ webinar }: { webinar: WebinarDetail }) => {
  const end = useEndWebinar();
  const { studio } = webinar;
  if (!studio || studio.status === "ENDED") return null;
  const studioUrl = `${window.location.origin}/${studio.joinCode}`;
  const isLive = webinar.state === "LIVE";
  return (
    <Card title="Studio">
      <p className="text-sm leading-relaxed text-fg-muted">
        {isLive
          ? `You're live. ${webinar.watching} watching now.`
          : webinar.state === "UPCOMING"
            ? "Open the studio, get your speakers in, then press Go live and Start webinar. Nobody sees or hears you before that."
            : "The webinar has ended, but the studio is still open."}
      </p>
      <div className="mt-4 flex flex-wrap gap-2">
        <a
          href={studioUrl}
          target="_blank"
          rel="noreferrer"
          className="flex h-9 items-center gap-2 rounded-lg bg-brand px-3.5 text-sm font-semibold text-white transition-colors hover:bg-brand/90"
        >
          <Video size={15} />
          Open studio
        </a>
        {isLive && (
          <button
            type="button"
            disabled={end.isPending}
            onClick={() =>
              end.mutate(webinar.id, {
                onSuccess: () => toast.success("Webinar ended."),
                onError: (error) =>
                  toast.error(apiErrorMessage(error, "Couldn't end the webinar.")),
              })
            }
            className="flex h-9 cursor-pointer items-center gap-2 rounded-lg border border-danger/40 px-3.5 text-sm font-medium text-danger transition-colors hover:bg-danger/10 disabled:opacity-50"
          >
            {end.isPending && <Loader2 size={15} className="animate-spin" />}
            End webinar
          </button>
        )}
      </div>
      <p className="mb-2 mt-5 text-xs font-medium text-fg-subtle">
        Link for your speakers (not for viewers)
      </p>
      <LinkRow url={studioUrl} what="Speaker link" />
    </Card>
  );
};

/** Opens in Excel as text: a name like "=1+1" mustn't run as a formula. */
const csvCell = (value: string) => {
  const safe = /^[=+\-@\t\r]/.test(value) ? `'${value}` : value;
  return `"${safe.replace(/"/g, '""')}"`;
};

const downloadCsv = (title: string, people: WebinarRegistration[]) => {
  const rows = [
    ["Name", "Email", "Signed up", "First watched"],
    ...people.map((p) => [
      p.name,
      p.email,
      new Date(p.createdAt).toLocaleString(),
      p.joinedAt ? new Date(p.joinedAt).toLocaleString() : "",
    ]),
  ];
  // The mark at the start makes Excel read it as UTF-8.
  const csv = `\ufeff${rows.map((row) => row.map(csvCell).join(",")).join("\r\n")}`;
  const url = URL.createObjectURL(new Blob([csv], { type: "text/csv" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = `${title.replace(/[^\p{L}\p{N} _-]/gu, "").trim() || "webinar"} sign-ups.csv`;
  a.click();
  URL.revokeObjectURL(url);
};

const SignUps = ({ webinar }: { webinar: WebinarDetail }) => {
  const people = webinar.registrations;
  const { emailInvites: canEmail } = useSession();
  return (
    <Card
      title={`Sign-ups (${people.length})`}
      action={
        people.length > 0 && (
          <button
            type="button"
            onClick={() => downloadCsv(webinar.title, people)}
            className="flex h-8 cursor-pointer items-center gap-1.5 rounded-lg bg-muted px-3 text-xs font-medium text-foreground transition-opacity hover:opacity-85"
          >
            <Download size={13} />
            Download list
          </button>
        )
      }
    >
      {people.length === 0 ? (
        <p className="py-6 text-center text-sm text-fg-muted">
          Nobody yet. Share the sign-up page to get people in.
        </p>
      ) : (
        <ul className="-mx-2 max-h-[480px] overflow-y-auto">
          {people.map((p) => (
            <li key={p.id} className="flex items-center gap-3 px-2 py-2.5">
              <span className="flex size-8 shrink-0 items-center justify-center rounded-full bg-muted text-xs font-semibold text-fg-muted">
                {p.name.charAt(0).toUpperCase()}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium text-foreground">
                  {p.name}
                </span>
                <span className="block truncate text-xs text-fg-subtle">{p.email}</span>
              </span>
              <span className="shrink-0 text-right text-xs text-fg-subtle">
                {p.joinedAt ? (
                  <span className="text-success">Watched</span>
                ) : canEmail && !p.emailedAt ? (
                  "Not emailed yet"
                ) : (
                  new Date(p.createdAt).toLocaleDateString(undefined, {
                    month: "short",
                    day: "numeric",
                  })
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
    </Card>
  );
};

const DashboardWebinarPage = () => {
  const { id = "" } = useParams();
  const navigate = useNavigate();
  const { data: webinar, isLoading } = useWebinar(id);
  const remove = useDeleteWebinar();
  const [editing, setEditing] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const deleteDialog = usePresence(deleting);
  const { emailInvites: canEmail } = useSession();

  if (isLoading) {
    return (
      <div className="mx-auto mt-8 h-64 w-full max-w-5xl animate-pulse rounded-xl bg-muted" />
    );
  }
  if (!webinar) {
    return (
      <div className="mx-auto flex max-w-sm flex-col items-center gap-4 pt-[15vh] text-center">
        <PageTitle title="Webinar" />
        <p className="text-sm text-fg-muted">This webinar doesn't exist anymore.</p>
        <Link
          to="/dashboard/webinar"
          className="flex h-9 items-center rounded-lg bg-muted px-3.5 text-sm font-medium text-foreground"
        >
          All webinars
        </Link>
      </div>
    );
  }

  const isLiveKind = webinar.kind === "LIVE";
  const cancels = webinar.state === "UPCOMING" && webinar.registered > 0;

  const confirmDelete = () => {
    setDeleting(false);
    remove.mutate(webinar.id, {
      onSuccess: () => {
        toast.success(cancels ? "Webinar cancelled." : "Webinar deleted.");
        navigate("/dashboard/webinar", { replace: true });
      },
      onError: (error) =>
        toast.error(apiErrorMessage(error, "Couldn't delete the webinar.")),
    });
  };

  return (
    <div className="mx-auto flex w-full max-w-5xl flex-col gap-6 pb-10 pt-2 md:pt-6">
      <PageTitle title={webinar.title} />
      <div>
        <Link
          to="/dashboard/webinar"
          className="inline-flex items-center gap-1.5 text-sm text-fg-muted transition-colors hover:text-foreground"
        >
          <ArrowLeft size={15} />
          Webinars
        </Link>
        <div className="mt-3 flex flex-wrap items-start justify-between gap-4">
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-3">
              <h1 className="text-xl font-semibold text-foreground [overflow-wrap:anywhere]">
                {webinar.title}
              </h1>
              <WebinarStateBadge state={webinar.state} />
            </div>
            <p className="mt-1.5 text-sm text-fg-muted">
              {webinar.startsAt
                ? `${formatWebinarTime(webinar.startsAt)} · ${webinar.durationMinutes} min`
                : "On demand"}
              {webinar.attended > 0 && ` · ${webinar.attended} watched`}
            </p>
          </div>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={() => setEditing(true)}
              className="flex h-9 cursor-pointer items-center gap-2 rounded-lg bg-muted px-3.5 text-sm font-medium text-foreground transition-opacity hover:opacity-85"
            >
              <Pencil size={14} />
              Edit
            </button>
            {webinar.state !== "LIVE" && (
              <button
                type="button"
                onClick={() => setDeleting(true)}
                disabled={remove.isPending}
                aria-label="Delete webinar"
                title="Delete webinar"
                className="flex size-9 cursor-pointer items-center justify-center rounded-lg text-fg-subtle transition-colors hover:bg-danger/10 hover:text-danger disabled:opacity-50"
              >
                <Trash2 size={16} />
              </button>
            )}
          </div>
        </div>
      </div>

      <div className="grid items-start gap-5 lg:grid-cols-2">
        <div className="flex min-w-0 flex-col gap-5">
          {webinar.state === "DRAFT" && (
            <Card title="Add the video">
              <WebinarVideo webinar={webinar} />
            </Card>
          )}
          <Card title="Sign-up page">
            <p className="mb-4 text-sm leading-relaxed text-fg-muted">
              {webinar.state === "DRAFT"
                ? "People can sign up here once there's a video."
                : webinar.state === "ENDED"
                  ? "Sign-up is closed. Add a replay below to open it again."
                  : `Share this with your audience. They sign up with a name and email, and watch on the same page${canEmail ? ". We email them their link" : ""}.`}
            </p>
            <LinkRow url={webinar.url} what="Sign-up link" open />
          </Card>
          <StudioCard webinar={webinar} />
          {webinar.state !== "DRAFT" && (!isLiveKind || webinar.endedAt) && (
            <Card title={isLiveKind ? "Replay" : "Video"}>
              {isLiveKind && !webinar.hasVideo && (
                <p className="mb-4 text-sm leading-relaxed text-fg-muted">
                  Add a video so people who missed it can still sign up and watch.
                </p>
              )}
              <WebinarVideo webinar={webinar} />
            </Card>
          )}
        </div>
        <SignUps webinar={webinar} />
      </div>

      {editing && (
        <WebinarModal
          kind={webinar.kind}
          webinar={webinar}
          onClose={() => setEditing(false)}
        />
      )}
      {deleteDialog.rendered && (
        <CallWarningDialog
          title={cancels ? "Cancel this webinar?" : "Delete this webinar?"}
          description={
            cancels
              ? `The sign-up page will say it's cancelled${canEmail ? `, and the people who signed up (${webinar.registered}) get an email` : ""}. This can't be undone.`
              : "The sign-up page, the list of sign-ups and any uploaded video go with it. This can't be undone."
          }
          confirmLabel={cancels ? "Cancel webinar" : "Delete"}
          cancelLabel="Keep it"
          onCancel={() => setDeleting(false)}
          onConfirm={confirmDelete}
          isClosing={deleteDialog.isClosing}
        />
      )}
    </div>
  );
};

export default DashboardWebinarPage;
