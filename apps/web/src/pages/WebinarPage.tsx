/**
 * Public webinar page (/webinar/:slug): sign up, wait, then watch live or watch
 * the video. No account needed. Signing up gives the person a token, kept in
 * this browser and in the link they get by email (?t=…).
 */
import { lazy, Suspense, useEffect, useState } from "react";
import { CalendarPlus, Check, Loader2 } from "lucide-react";
import { useParams } from "react-router-dom";
import AppLoader from "@/components/shared/AppLoader";
import PageTitle from "@/components/shared/PageTitle";
import VideoPlayer from "@/components/shared/VideoPlayer";
import { useNow } from "@/hooks/useNow";
import { apiErrorMessage } from "@/hooks/useStreaming";
import {
  googleCalendarUrl,
  isInvalidWatchLink,
  usePublicWebinar,
  useRegisterForWebinar,
  useWebinarWatch,
  type PublicWebinar,
} from "@/hooks/useWebinars";

// The video call code only downloads once there's something live to watch.
const LiveViewer = lazy(() => import("@/components/webinar/LiveViewer"));

const storageKey = (slug: string) => `casatune-webinar:${slug}`;

const readToken = (slug: string) => {
  try {
    return (
      new URLSearchParams(window.location.search).get("t") ||
      localStorage.getItem(storageKey(slug))
    );
  } catch {
    return null;
  }
};

const saveToken = (slug: string, token: string | null) => {
  try {
    if (token) localStorage.setItem(storageKey(slug), token);
    else localStorage.removeItem(storageKey(slug));
  } catch {
    // Private browsing without storage: it works until the page is closed.
  }
};

const Notice = ({ title, text }: { title: string; text: string }) => (
  <div className="rounded-xl border border-border bg-background p-6">
    <h2 className="text-base font-semibold text-foreground">{title}</h2>
    <p className="mt-1.5 text-sm leading-relaxed text-fg-muted">{text}</p>
  </div>
);

const SignUpForm = ({
  slug,
  webinar,
  onDone,
  badLink,
}: {
  slug: string;
  webinar: PublicWebinar;
  onDone: (token: string) => void;
  /** They came with a link that doesn't work. */
  badLink: boolean;
}) => {
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [website, setWebsite] = useState("");
  const register = useRegisterForWebinar(slug);
  const now = webinar.state !== "UPCOMING";
  const field =
    "h-11 w-full rounded-lg border border-border bg-primary/40 px-3 text-sm text-foreground outline-none transition-colors placeholder:text-fg-faint focus:border-fg-subtle";

  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        register.mutate({ name, email, website }, { onSuccess: ({ token }) => onDone(token) });
      }}
      className="flex flex-col gap-4 rounded-xl border border-border bg-background p-6"
    >
      <h2 className="text-lg font-semibold text-foreground">
        {now ? "Sign up to watch" : "Save your spot"}
      </h2>
      {badLink && (
        <p className="text-sm text-danger">
          That watch link doesn't work anymore. Sign up again to watch.
        </p>
      )}
      <label className="flex flex-col gap-1.5 text-sm font-medium text-fg-muted">
        Name
        <input
          required
          value={name}
          onChange={(e) => setName(e.target.value)}
          maxLength={80}
          autoComplete="name"
          className={field}
        />
      </label>
      <label className="flex flex-col gap-1.5 text-sm font-medium text-fg-muted">
        Email
        <input
          required
          type="email"
          value={email}
          onChange={(e) => setEmail(e.target.value)}
          maxLength={254}
          autoComplete="email"
          className={field}
        />
      </label>
      {/* People never see this one; bots fill in everything. */}
      <input
        tabIndex={-1}
        aria-hidden
        autoComplete="off"
        name="website"
        value={website}
        onChange={(e) => setWebsite(e.target.value)}
        className="absolute -left-[9999px] h-px w-px"
      />
      {register.isError && (
        <p role="alert" className="text-sm text-danger">
          {apiErrorMessage(register.error, "Couldn't sign you up. Try again.")}
        </p>
      )}
      <button
        type="submit"
        disabled={register.isPending}
        className="flex h-11 cursor-pointer items-center justify-center rounded-lg bg-brand text-sm font-semibold text-white transition-colors hover:bg-brand/90 disabled:opacity-60"
      >
        {register.isPending ? (
          <Loader2 size={17} className="animate-spin" aria-label="Signing up" />
        ) : now ? (
          "Watch now"
        ) : (
          "Sign up"
        )}
      </button>
      <p className="text-xs leading-5 text-fg-subtle">
        {webinar.host.name} sees your name and email, and whether you watched.
        {webinar.sendsEmail && " You get your link by email."}
      </p>
    </form>
  );
};

const Countdown = ({ to }: { to: number }) => {
  const now = useNow();
  const left = Math.floor((to - now) / 1000);
  if (left <= 0) {
    return (
      <p className="flex items-center gap-2 text-sm text-foreground">
        <Loader2 size={15} className="animate-spin text-fg-subtle" />
        Starting soon. Keep this page open.
      </p>
    );
  }
  const parts: [number, string][] = [
    [Math.floor(left / 86_400), "days"],
    [Math.floor(left / 3600) % 24, "hours"],
    [Math.floor(left / 60) % 60, "min"],
    [left % 60, "sec"],
  ];
  return (
    <div role="timer" className="grid grid-cols-4 gap-2">
      {parts.map(([value, unit]) => (
        <div key={unit} className="rounded-lg bg-muted py-3 text-center">
          <div className="text-xl font-semibold tabular-nums text-foreground">{value}</div>
          <div className="text-xs text-fg-subtle">{unit}</div>
        </div>
      ))}
    </div>
  );
};

const WaitingCard = ({ webinar, link }: { webinar: PublicWebinar; link: string }) => (
  <div className="flex flex-col gap-5 rounded-xl border border-border bg-background p-6">
    <div>
      <h2 className="flex items-center gap-2 text-lg font-semibold text-foreground">
        <span className="flex size-6 items-center justify-center rounded-full bg-success/15 text-success">
          <Check size={14} strokeWidth={3} />
        </span>
        You're signed up
      </h2>
      <p className="mt-1.5 text-sm leading-relaxed text-fg-muted">
        It starts on this page by itself.
        {webinar.sendsEmail
          ? " Your link is on its way by email too."
          : " Come back here at that time, in this browser."}
      </p>
    </div>
    {webinar.startsAt && (
      <>
        <Countdown to={Date.parse(webinar.startsAt)} />
        <a
          href={googleCalendarUrl({
            title: webinar.title,
            startsAt: webinar.startsAt,
            durationMinutes: webinar.durationMinutes,
            link,
          })}
          target="_blank"
          rel="noreferrer"
          className="flex h-10 items-center justify-center gap-2 rounded-lg bg-muted text-sm font-medium text-foreground transition-opacity hover:opacity-85"
        >
          <CalendarPlus size={16} />
          Add to Google Calendar
        </a>
      </>
    )}
  </div>
);

const About = ({ webinar }: { webinar: PublicWebinar }) => (
  <div className="min-w-0">
    {webinar.state === "LIVE" ? (
      <p className="inline-flex items-center gap-1.5 rounded-md bg-red-600 px-2 py-1 text-xs font-semibold text-white">
        <span className="size-1.5 rounded-full bg-white" />
        Live now
      </p>
    ) : (
      <p className="text-sm font-medium text-fg-muted">
        {webinar.startsAt && webinar.state !== "WATCH"
          ? `${new Date(webinar.startsAt).toLocaleString(undefined, {
              weekday: "long",
              month: "long",
              day: "numeric",
              hour: "numeric",
              minute: "2-digit",
              timeZoneName: "short",
            })} · ${webinar.durationMinutes} min`
          : "Watch any time"}
      </p>
    )}
    <h1 className="mt-3 text-3xl font-semibold leading-tight tracking-tight text-foreground [overflow-wrap:anywhere] md:text-4xl">
      {webinar.title}
    </h1>
    <div className="mt-5 flex items-center gap-3">
      {webinar.host.avatar ? (
        <img
          src={webinar.host.avatar}
          alt=""
          referrerPolicy="no-referrer"
          className="size-9 rounded-full object-cover"
        />
      ) : (
        <span className="flex size-9 items-center justify-center rounded-full bg-muted text-sm font-semibold text-fg-muted">
          {webinar.host.name.charAt(0).toUpperCase()}
        </span>
      )}
      <span className="text-sm text-fg-muted">
        Hosted by <span className="font-medium text-foreground">{webinar.host.name}</span>
      </span>
    </div>
    {webinar.description && (
      <p className="mt-6 max-w-prose whitespace-pre-line text-base leading-relaxed text-fg-muted [overflow-wrap:anywhere]">
        {webinar.description}
      </p>
    )}
  </div>
);

const WebinarPage = () => {
  const { slug = "" } = useParams();
  const [token, setToken] = useState(() => readToken(slug));
  const [badLink, setBadLink] = useState(false);
  const { data: webinar, isLoading, error, refetch } = usePublicWebinar(slug);
  const watch = useWebinarWatch(slug, token);

  // Out of the address bar, so sharing the page doesn't share their own link.
  useEffect(() => {
    if (token) saveToken(slug, token);
    if (window.location.search.includes("t=")) {
      window.history.replaceState(window.history.state, "", window.location.pathname);
    }
  }, [slug, token]);

  const invalid = isInvalidWatchLink(watch.error);
  useEffect(() => {
    if (!invalid) return;
    saveToken(slug, null);
    setToken(null);
    setBadLink(true);
  }, [invalid, slug]);

  if (isLoading) return <AppLoader />;
  if (!webinar) {
    return (
      <main className="flex min-h-dvh items-center justify-center bg-background p-6">
        <PageTitle title="Webinar" />
        <div className="max-w-sm text-center">
          <h1 className="text-lg font-semibold text-foreground">
            {isInvalidWatchLink(error) ? "Webinar not found" : "Couldn't load the webinar"}
          </h1>
          <p className="mt-2 text-sm text-fg-muted">
            {isInvalidWatchLink(error)
              ? "Check the link, or ask whoever sent it for a new one."
              : "Check your connection and try again."}
          </p>
          {!isInvalidWatchLink(error) && (
            <button
              type="button"
              onClick={() => void refetch()}
              className="mt-4 h-9 cursor-pointer rounded-lg bg-muted px-4 text-sm font-medium text-foreground"
            >
              Try again
            </button>
          )}
        </div>
      </main>
    );
  }

  // The watch answer is asked for more often, so it knows first.
  const state = (token && watch.data?.state) || webinar.state;
  const shown: PublicWebinar = {
    ...webinar,
    state,
    startsAt: (token && watch.data?.startsAt) || webinar.startsAt,
  };

  if (state === "LIVE" && token && watch.data?.live) {
    return (
      <>
        <PageTitle title={webinar.title} />
        <Suspense fallback={<AppLoader />}>
          <LiveViewer
            title={webinar.title}
            live={watch.data.live}
            onLeft={() => void watch.refetch()}
          />
        </Suspense>
      </>
    );
  }

  const videoUrl = state === "WATCH" ? watch.data?.videoUrl : null;

  let side: React.ReactNode;
  if (state === "CANCELLED") {
    side = <Notice title="This webinar was cancelled" text={`${webinar.host.name} called it off.`} />;
  } else if (state === "ENDED") {
    side = (
      <Notice
        title="This webinar has ended"
        text={token ? "Thanks for watching. If there's a replay, it will be here." : "If there's a replay, it will be here."}
      />
    );
  } else if (state === "DRAFT") {
    side = <Notice title="Not ready yet" text="The video isn't up yet. Check back later." />;
  } else if (!token) {
    side = (
      <SignUpForm
        slug={slug}
        webinar={shown}
        badLink={badLink}
        onDone={(newToken) => {
          setBadLink(false);
          setToken(newToken);
        }}
      />
    );
  } else if (watch.data?.full) {
    side = (
      <Notice
        title="The webinar is full"
        text="Too many people are watching right now. Keep this page open: you get in when someone leaves."
      />
    );
  } else if (state === "UPCOMING") {
    side = <WaitingCard webinar={shown} link={`${window.location.origin}/webinar/${slug}`} />;
  } else if (state === "WATCH" && watch.data && !videoUrl) {
    side = <Notice title="The video isn't available" text={`Ask ${webinar.host.name} about it.`} />;
  } else if (watch.isError) {
    side = <Notice title="Connection trouble" text="Trying again. Keep this page open." />;
  } else {
    side = !videoUrl && (
      <div className="flex h-40 items-center justify-center rounded-xl border border-border bg-background">
        <Loader2 className="animate-spin text-fg-subtle" aria-label="Loading" />
      </div>
    );
  }

  return (
    <main className="min-h-dvh bg-[#f9f9fb] dark:bg-[#0f0f11]">
      <PageTitle title={webinar.title} />
      <div className="mx-auto flex w-full max-w-5xl flex-col gap-8 px-5 py-8 md:gap-12 md:py-12">
        <div className="flex items-center gap-2.5">
          <img src="/logo/logo-light.svg" alt="" className="w-5 dark:hidden" />
          <img src="/logo/logo-dark.svg" alt="" className="hidden w-5 dark:block" />
          <span className="text-sm font-bold uppercase tracking-wide text-foreground">
            CasaTune
          </span>
        </div>
        {videoUrl && (
          <div className="aspect-video w-full overflow-hidden rounded-xl bg-black">
            <VideoPlayer src={videoUrl} />
          </div>
        )}
        <div
          className={
            side ? "grid items-start gap-8 md:grid-cols-[minmax(0,1fr)_360px] md:gap-14" : ""
          }
        >
          <About webinar={shown} />
          {side}
        </div>
      </div>
    </main>
  );
};

export default WebinarPage;
