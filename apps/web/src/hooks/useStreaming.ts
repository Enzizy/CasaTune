/**
 * Livestreaming: saved destinations (YouTube, Facebook, Twitch, custom RTMP)
 * and the live state of a space. Stream keys are write-only: the server
 * returns only a hint like "••••abcd".
 */

import { useRoomInfo } from "@livekit/components-react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isAxiosError } from "axios";
import { useMemo } from "react";

import api from "@/lib/axiosInstance";

export type StreamPlatform = "YOUTUBE" | "FACEBOOK" | "TWITCH" | "CUSTOM";
export type StreamLayout = "speaker" | "grid" | "single-speaker";
export type StreamQuality = "p720" | "p1080";

export interface StreamDestination {
  id: string;
  platform: StreamPlatform;
  name: string;
  ingestUrl: string;
  streamKeyHint: string;
  createdAt: string;
  updatedAt: string;
}

export interface StreamTarget {
  destinationId: string;
  platform: StreamPlatform;
  name: string;
  status: "ACTIVE" | "REMOVED" | "FAILED";
  error: string | null;
  addedAt: string;
}

export interface LiveStream {
  id: string;
  spaceId: string;
  startedBy: string;
  layout: StreamLayout;
  /** People with their camera off appear as a picture-and-name tile. */
  showCameraOff: boolean;
  status: "STARTING" | "LIVE" | "ENDING" | "ENDED" | "FAILED";
  error: string | null;
  startedAt: string;
  endedAt: string | null;
  targets: StreamTarget[];
}

interface Envelope<T> {
  success: boolean;
  data: T;
  message: string;
}

export const PLATFORMS: Record<
  StreamPlatform,
  { label: string; defaultIngest: string | null; keyHelp: string; keyUrl?: string }
> = {
  YOUTUBE: {
    label: "YouTube",
    defaultIngest: "rtmps://a.rtmps.youtube.com/live2",
    keyHelp: "YouTube Studio → Create → Go live → Stream key",
    keyUrl: "https://studio.youtube.com",
  },
  FACEBOOK: {
    label: "Facebook",
    defaultIngest: "rtmps://live-api-s.facebook.com:443/rtmp",
    keyHelp: "Facebook Live Producer → Streaming software → Stream key",
    keyUrl: "https://www.facebook.com/live/producer",
  },
  TWITCH: {
    label: "Twitch",
    defaultIngest: "rtmp://live.twitch.tv/app",
    keyHelp: "Twitch Creator Dashboard → Settings → Stream → Primary stream key",
    keyUrl: "https://dashboard.twitch.tv/settings/stream",
  },
  CUSTOM: {
    label: "Custom RTMP",
    defaultIngest: null,
    keyHelp: "The server URL and stream key from your platform (LinkedIn, Kick, X, your own server…).",
  },
};

export const LAYOUTS: { id: StreamLayout; label: string; hint: string }[] = [
  { id: "speaker", label: "Speaker", hint: "Active speaker large, others in a strip" },
  { id: "grid", label: "Grid", hint: "Everyone the same size" },
  { id: "single-speaker", label: "Solo", hint: "Only whoever is talking" },
];

/** Pull the server's message out of an axios error. */
export const apiErrorMessage = (error: unknown, fallback: string) =>
  isAxiosError(error) && typeof error.response?.data?.message === "string"
    ? (error.response.data.message as string)
    : fallback;

const DESTINATIONS_KEY = ["stream-destinations"] as const;
const streamKey = (spaceId: string) => ["space-stream", spaceId] as const;

// ── Destinations ──────────────────────────────────────────────────────────

export const useStreamDestinations = (enabled = true) =>
  useQuery({
    queryKey: DESTINATIONS_KEY,
    queryFn: async () => {
      const { data } = await api.get<Envelope<StreamDestination[]>>(
        "/stream/destinations",
      );
      return data.data;
    },
    enabled,
    staleTime: 60_000,
  });

export interface DestinationInput {
  platform: StreamPlatform;
  name?: string;
  ingestUrl?: string;
  streamKey: string;
}

export const useCreateDestination = () => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (input: DestinationInput) => {
      const { data } = await api.post<Envelope<StreamDestination>>(
        "/stream/destinations",
        input,
      );
      return data.data;
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: DESTINATIONS_KEY }),
  });
};

export const useUpdateDestination = () => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({
      id,
      ...input
    }: { id: string } & Partial<Omit<DestinationInput, "platform">>) => {
      const { data } = await api.patch<Envelope<StreamDestination>>(
        `/stream/destinations/${id}`,
        input,
      );
      return data.data;
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: DESTINATIONS_KEY }),
  });
};

export const useDeleteDestination = () => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      await api.delete(`/stream/destinations/${id}`);
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: DESTINATIONS_KEY }),
  });
};

// ── Live state of a space (hosts and co-hosts) ────────────────────────────

export const useSpaceStream = (spaceId: string | undefined, enabled = true) =>
  useQuery({
    queryKey: streamKey(spaceId ?? ""),
    queryFn: async () => {
      const { data } = await api.get<
        Envelope<{ live: boolean; stream: LiveStream | null }>
      >(`/space/${spaceId}/stream`);
      return data.data.stream;
    },
    enabled: enabled && !!spaceId,
    // Egress status changes arrive through LiveKit's webhook, so poll while
    // the panel is open: fast while starting, slower once steady.
    refetchInterval: (query) => {
      const status = query.state.data?.status;
      if (status === "STARTING" || status === "ENDING") return 2_000;
      return 10_000;
    },
  });

const useStreamMutation = <TInput, TOutput = LiveStream | null>(
  spaceId: string | undefined,
  run: (input: TInput) => Promise<TOutput>,
) => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: run,
    onSettled: () =>
      queryClient.invalidateQueries({ queryKey: streamKey(spaceId ?? "") }),
  });
};

export const useStartStream = (spaceId: string | undefined) =>
  useStreamMutation(
    spaceId,
    async (input: {
      destinationIds: string[];
      layout: StreamLayout;
      quality: StreamQuality;
      showCameraOff: boolean;
    }) => {
      const { data } = await api.post<Envelope<LiveStream>>(
        `/space/${spaceId}/stream/start`,
        input,
        // Egress can take a while to accept the job.
        { timeout: 30_000 },
      );
      return data.data;
    },
  );

export const useStopStream = (spaceId: string | undefined) =>
  useStreamMutation(spaceId, async () => {
    await api.post(`/space/${spaceId}/stream/stop`, undefined, { timeout: 30_000 });
    return null;
  });

export const useChangeStreamDestinations = (spaceId: string | undefined) =>
  useStreamMutation(
    spaceId,
    async (input: { add?: string[]; remove?: string[] }) => {
      const { data } = await api.post<Envelope<LiveStream>>(
        `/space/${spaceId}/stream/destinations`,
        input,
        { timeout: 30_000 },
      );
      return data.data;
    },
  );

/** Change the layout and/or the camera-off option while live. */
export const useUpdateStreamOptions = (spaceId: string | undefined) =>
  useStreamMutation(
    spaceId,
    async (input: { layout?: StreamLayout; showCameraOff?: boolean }) => {
      await api.patch(`/space/${spaceId}/stream/layout`, input);
      return null;
    },
  );

// ── What everyone in the room sees ────────────────────────────────────────

export interface RoomLiveState {
  startedAt: string;
  layout: StreamLayout;
  showCameraOff?: boolean;
}

/**
 * Live state broadcast through LiveKit room metadata, so guests (who can't
 * call the stream API) see it too. Must be used inside <LiveKitRoom>.
 */
export const useRoomLiveState = (): RoomLiveState | null => {
  const { metadata } = useRoomInfo();
  return useMemo(() => {
    if (!metadata) return null;
    try {
      const parsed = JSON.parse(metadata) as {
        casatune?: { live?: RoomLiveState | null };
      };
      return parsed.casatune?.live ?? null;
    } catch {
      return null;
    }
  }, [metadata]);
};

/** "0:42", "12:05", "1:02:33" since `startedAt`. */
export const formatElapsed = (startedAt: string, now: number) => {
  const total = Math.max(0, Math.floor((now - new Date(startedAt).getTime()) / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
};
