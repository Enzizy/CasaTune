import { useState } from "react";
import { CalendarClock, ChevronRight, Play, Presentation } from "lucide-react";
import { Link, useNavigate } from "react-router-dom";
import PageTitle from "@/components/shared/PageTitle";
import WebinarModal from "@/components/Dashboard/webinars/WebinarModal";
import WebinarStateBadge from "@/components/Dashboard/webinars/WebinarStateBadge";
import {
  formatWebinarTime,
  useWebinars,
  type Webinar,
  type WebinarKind,
} from "@/hooks/useWebinars";

/** A month with one day picked. */
const CalendarArt = () => (
  <div className="w-[62%] rounded-lg bg-[#0f0f11] p-4 shadow-xl shadow-black/30">
    <div className="grid grid-cols-7 gap-2">
      {Array.from({ length: 35 }, (_, i) => (
        <span
          key={i}
          className={`aspect-square ${
            i === 17
              ? "scale-150 rounded-full bg-red-500"
              : `rounded-[3px] ${i < 17 || i > 31 ? "bg-white/15" : "bg-white/70"}`
          }`}
        />
      ))}
    </div>
  </div>
);

/** A video that waits to be played. */
const VideoArt = () => (
  <div className="relative flex w-[62%] flex-col gap-3 rounded-lg bg-[#0f0f11] p-3 shadow-xl shadow-black/30">
    <div className="flex aspect-video items-center justify-center rounded bg-white/10">
      <span className="flex size-11 items-center justify-center rounded-full bg-white text-[#0f0f11]">
        <Play size={18} className="ml-0.5" fill="currentColor" />
      </span>
    </div>
    <div className="h-1.5 overflow-hidden rounded-full bg-white/15">
      <div className="h-full w-2/5 rounded-full bg-red-500" />
    </div>
  </div>
);

const START_CARDS = [
  {
    kind: "LIVE",
    title: "Schedule a live webinar",
    text: "Pick a date, share the sign-up page, and go live from your studio.",
    action: "Schedule",
    Art: CalendarArt,
  },
  {
    kind: "ON_DEMAND",
    title: "Create an on-demand webinar",
    text: "Turn a video into a webinar people sign up for and watch any time.",
    action: "Create",
    Art: VideoArt,
  },
] as const;

const StartCards = ({ onPick }: { onPick: (kind: WebinarKind) => void }) => (
  <div className="mx-auto flex w-full max-w-3xl flex-col items-center pt-6 md:pt-[8vh]">
    <h1 className="text-center text-2xl font-semibold tracking-tight text-foreground">
      Get started with webinars
    </h1>
    <div className="mt-10 grid w-full gap-10 sm:grid-cols-2">
      {START_CARDS.map(({ kind, title, text, action, Art }) => (
        <div key={kind} className="flex flex-col">
          <div
            aria-hidden
            className="flex aspect-[4/3] items-center justify-center overflow-hidden rounded-xl bg-linear-to-br from-[#0041aa] to-[#3b82f6]"
          >
            <Art />
          </div>
          <h2 className="mt-5 text-base font-semibold text-foreground">{title}</h2>
          <p className="mt-1.5 flex-1 text-sm leading-relaxed text-fg-muted">{text}</p>
          <button
            type="button"
            onClick={() => onPick(kind)}
            aria-label={title}
            className="mt-4 h-10 cursor-pointer rounded-lg bg-brand text-sm font-semibold text-white transition-colors hover:bg-brand/90"
          >
            {action}
          </button>
        </div>
      ))}
    </div>
  </div>
);

const Row = ({ webinar }: { webinar: Webinar }) => (
  <li className="border-b border-border/50 last:border-0">
    <Link
      to={`/dashboard/webinar/${webinar.id}`}
      className="flex items-center gap-4 px-4 py-3.5 transition-colors hover:bg-muted/50"
    >
      <span className="flex size-10 shrink-0 items-center justify-center rounded-lg bg-muted text-fg-muted">
        {webinar.kind === "LIVE" ? <Presentation size={18} /> : <Play size={18} />}
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-medium text-foreground">
          {webinar.title}
        </span>
        <span className="mt-0.5 block truncate text-xs text-fg-subtle">
          {webinar.startsAt ? formatWebinarTime(webinar.startsAt) : "On demand"}
          {" · "}
          {webinar.registered} signed up
        </span>
      </span>
      <WebinarStateBadge state={webinar.state} />
      <ChevronRight size={16} className="shrink-0 text-fg-subtle max-sm:hidden" />
    </Link>
  </li>
);

const DashboardWebinarsPage = () => {
  const navigate = useNavigate();
  const { data: webinars, isLoading, isError, refetch } = useWebinars();
  const [creating, setCreating] = useState<WebinarKind | null>(null);

  return (
    <>
      <PageTitle title="Webinars" />
      {isLoading ? (
        <div className="mx-auto mt-8 h-64 w-full max-w-4xl animate-pulse rounded-xl bg-muted" />
      ) : isError ? (
        <div className="mx-auto mt-8 flex w-full max-w-4xl items-center justify-between rounded-xl border border-border p-4 text-sm text-fg-muted">
          Couldn't load your webinars.
          <button
            type="button"
            onClick={() => void refetch()}
            className="h-8 cursor-pointer rounded-lg bg-muted px-3 text-xs font-medium text-foreground"
          >
            Retry
          </button>
        </div>
      ) : !webinars?.length ? (
        <StartCards onPick={setCreating} />
      ) : (
        <div className="mx-auto flex w-full max-w-4xl flex-col gap-5 pt-4 md:pt-8">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <h1 className="text-xl font-semibold text-foreground">Webinars</h1>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={() => setCreating("ON_DEMAND")}
                className="flex h-9 cursor-pointer items-center gap-2 rounded-lg bg-muted px-3.5 text-sm font-medium text-foreground transition-opacity hover:opacity-85"
              >
                <Play size={15} />
                On-demand
              </button>
              <button
                type="button"
                onClick={() => setCreating("LIVE")}
                className="flex h-9 cursor-pointer items-center gap-2 rounded-lg bg-brand px-3.5 text-sm font-semibold text-white transition-colors hover:bg-brand/90"
              >
                <CalendarClock size={15} />
                Schedule live
              </button>
            </div>
          </div>
          <ul className="overflow-hidden rounded-xl border border-border/50 bg-background">
            {webinars.map((webinar) => (
              <Row key={webinar.id} webinar={webinar} />
            ))}
          </ul>
        </div>
      )}

      {creating && (
        <WebinarModal
          kind={creating}
          onClose={() => setCreating(null)}
          onCreated={(webinar) => navigate(`/dashboard/webinar/${webinar.id}`)}
        />
      )}
    </>
  );
};

export default DashboardWebinarsPage;
