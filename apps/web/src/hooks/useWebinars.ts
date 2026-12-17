/**
 * Webinars: the host's side (dashboard and studio) and the public page where
 * people sign up and watch.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isAxiosError } from "axios";
import { putWithProgress } from "@/hooks/useChunkUploader";
import type { StreamLayout } from "@/hooks/useStreaming";
import api from "@/lib/axiosInstance";

export type WebinarKind = "LIVE" | "ON_DEMAND";

/** DRAFT: on-demand without a video yet. WATCH: there's a video to watch. */
export type WebinarState =
  | "DRAFT"
  | "UPCOMING"
  | "LIVE"
  | "WATCH"
  | "ENDED"
  | "CANCELLED";

export interface Webinar {
  id: string;
  kind: WebinarKind;
  state: WebinarState;
  title: string;
  description: string;
  /** The public page. */
  url: string;
  startsAt: string | null;
  durationMinutes: number;
  layout: StreamLayout;
  liveAt: string | null;
  endedAt: string | null;
  createdAt: string;
  hasVideo: boolean;
  registered: number;
  attended: number;
  watching: number;
  maxViewers: number;
  /** The session it's made in; gone if it was deleted. */
  studio: { joinCode: string; status: string } | null;
}

export interface WebinarRegistration {
  id: string;
  name: string;
  email: string;
  /** First time they watched. */
  joinedAt: string | null;
  emailedAt: string | null;
  createdAt: string;
}

export interface WebinarDetail extends Webinar {
  registrations: WebinarRegistration[];
  videoUrl: string | null;
}

export interface WebinarInput {
  title: string;
  description: string;
  startsAt?: string;
  durationMinutes?: number;
}

export interface WebinarRecording {
  id: string;
  title: string;
  person: string | null;
  isScreenShare: boolean;
  /** Everyone in one video. */
  isCombined: boolean;
  durationMs: number | null;
  createdAt: string;
}

interface Envelope<T> {
  data: T;
}

const KEY = ["webinars"] as const;

const get = async <T>(url: string) => (await api.get<Envelope<T>>(url)).data.data;
const post = async <T>(url: string, body?: unknown) =>
  (await api.post<Envelope<T>>(url, body)).data.data;

// ── Host ─────────────────────────────────────────────────────────────────

export const useWebinars = () =>
  useQuery({
    queryKey: [...KEY, "list"],
    queryFn: () => get<Webinar[]>("/webinar"),
    refetchInterval: 30_000,
  });

export const useWebinar = (id: string) =>
  useQuery({
    queryKey: [...KEY, "detail", id],
    queryFn: () => get<WebinarDetail>(`/webinar/${id}`),
    refetchInterval: (query) =>
      query.state.data?.state === "LIVE" ? 5_000 : 20_000,
    retry: 1,
    // The video link in it changes on every fetch; keep playing the first one.
    structuralSharing: (before, after) => {
      const [a, b] = [before, after] as (WebinarDetail | undefined)[];
      return a?.videoUrl &&
        b?.videoUrl &&
        a.videoUrl.split("?")[0] === b.videoUrl.split("?")[0]
        ? { ...b, videoUrl: a.videoUrl }
        : after;
    },
  });

/** The webinar made in this studio session, if it has one. */
export const useSpaceWebinar = (spaceId: string) =>
  useQuery({
    queryKey: [...KEY, "space", spaceId],
    queryFn: () => get<Webinar | null>(`/webinar/space/${spaceId}`),
    refetchInterval: (query) =>
      query.state.data?.state === "LIVE" ? 5_000 : 30_000,
  });

export const useWebinarRecordings = () =>
  useQuery({
    queryKey: [...KEY, "recordings"],
    queryFn: () => get<WebinarRecording[]>("/webinar/recordings"),
  });

const useWebinarMutation = <TInput, TOutput>(
  mutationFn: (input: TInput) => Promise<TOutput>,
) => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn,
    onSuccess: () => {
      // A live webinar's studio session is on the calendar too.
      void queryClient.invalidateQueries({ queryKey: ["spaces"] });
      return queryClient.invalidateQueries({ queryKey: KEY });
    },
  });
};

export const useCreateWebinar = () =>
  useWebinarMutation((input: WebinarInput & { kind: WebinarKind }) =>
    post<Webinar>("/webinar", input),
  );

/** Fields left out stay as they are. */
export const useUpdateWebinar = () =>
  useWebinarMutation(
    ({
      id,
      ...input
    }: Partial<WebinarInput> & { id: string; layout?: StreamLayout }) =>
      api.patch(`/webinar/${id}`, input),
  );

export const useDeleteWebinar = () =>
  useWebinarMutation((id: string) => api.delete(`/webinar/${id}`));

export const useStartWebinar = () =>
  useWebinarMutation((id: string) => post<Webinar>(`/webinar/${id}/start`));

export const useEndWebinar = () =>
  useWebinarMutation((id: string) => post<Webinar>(`/webinar/${id}/end`));

/** A recording, or `null` to take the video off. */
export const useSetWebinarVideo = () =>
  useWebinarMutation(({ id, outputId }: { id: string; outputId: string | null }) =>
    post<Webinar>(`/webinar/${id}/video`, { outputId }),
  );

export const useUploadWebinarVideo = () =>
  useWebinarMutation(
    async ({
      id,
      file,
      onProgress,
    }: {
      id: string;
      file: File;
      onProgress: (fraction: number) => void;
    }) => {
      const { key, url } = await post<{ key: string; url: string }>(
        `/webinar/${id}/video/upload`,
        { contentType: file.type, size: file.size },
      );
      await putWithProgress(url, file, file.type, onProgress);
      return post<Webinar>(`/webinar/${id}/video`, { key });
    },
  );

// ── Public page ──────────────────────────────────────────────────────────

export interface PublicWebinar {
  title: string;
  description: string;
  kind: WebinarKind;
  state: WebinarState;
  startsAt: string | null;
  durationMinutes: number;
  host: { name: string; avatar: string | null };
  /** People get their watch link by email too. */
  sendsEmail: boolean;
}

export interface WebinarWatch {
  state: WebinarState;
  startsAt: string | null;
  /** Too many people are watching already. */
  full?: boolean;
  live?: { url: string; token: string };
  videoUrl?: string | null;
}

const isGone = (error: unknown) =>
  isAxiosError(error) && error.response?.status === 404;

export const usePublicWebinar = (slug: string) =>
  useQuery({
    queryKey: ["public-webinar", slug],
    queryFn: () => get<PublicWebinar>(`/webinar/public/${slug}`),
    refetchInterval: 30_000,
    retry: (count, error) => !isGone(error) && count < 3,
  });

export const useRegisterForWebinar = (slug: string) =>
  useMutation({
    mutationFn: (input: { name: string; email: string; website: string }) =>
      post<{ token: string }>(`/webinar/public/${slug}/register`, input),
  });

/**
 * What someone who signed up can watch right now. Keeps asking, also in a
 * background tab: that's how the page goes live by itself, and how the host
 * sees who's watching.
 */
export const useWebinarWatch = (slug: string, token: string | null) =>
  useQuery({
    queryKey: ["webinar-watch", slug, token],
    queryFn: () => post<WebinarWatch>(`/webinar/public/${slug}/watch`, { token }),
    enabled: !!token,
    refetchInterval: (query) => {
      const watch = query.state.data;
      if (isGone(query.state.error) || watch?.state === "WATCH") return false;
      if (watch?.state === "LIVE") return 15_000;
      if (watch?.state !== "UPCOMING") return 60_000;
      const startsIn = Date.parse(watch.startsAt ?? "") - Date.now();
      return startsIn < 15 * 60_000 ? 5_000 : 60_000;
    },
    refetchIntervalInBackground: true,
    refetchOnWindowFocus: (query) => query.state.data?.state !== "WATCH",
    staleTime: 0,
    retry: (count, error) => !isGone(error) && count < 3,
  });

export const isInvalidWatchLink = isGone;

// ── Small helpers ────────────────────────────────────────────────────────

/** "Thu, Dec 25, 10:00 AM" in the reader's own time. */
export const formatWebinarTime = (iso: string) =>
  new Date(iso).toLocaleString(undefined, {
    weekday: "short",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });

export const googleCalendarUrl = (webinar: {
  title: string;
  startsAt: string;
  durationMinutes: number;
  link: string;
}) => {
  const start = Date.parse(webinar.startsAt);
  const stamp = (ms: number) =>
    new Date(ms).toISOString().replace(/[-:]|\.\d{3}/g, "");
  const params = new URLSearchParams({
    action: "TEMPLATE",
    text: webinar.title,
    dates: `${stamp(start)}/${stamp(start + webinar.durationMinutes * 60_000)}`,
    details: `Watch: ${webinar.link}`,
  });
  return `https://calendar.google.com/calendar/render?${params}`;
};
