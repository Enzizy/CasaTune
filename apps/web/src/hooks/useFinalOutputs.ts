import {
  useMutation,
  useQuery,
  useQueryClient,
  type Query,
} from "@tanstack/react-query";
import api from "@/lib/axiosInstance";
import type {
  CombinedOptions,
  FinalOutput,
  GetOutputsBySpaceResponse,
  DownloadUrlResponse,
  DownloadFormat,
} from "@/types/outputTypes";

export const useGetOutputsBySpace = (
  spaceId: string,
  enabled: boolean = true,
  refetchInterval:
    | number
    | false
    | ((query: Query<FinalOutput[], Error>) => number | false) = false,
) => {
  return useQuery({
    queryKey: ["final-outputs", spaceId],
    queryFn: async () => {
      const { data } = await api.get<GetOutputsBySpaceResponse>(
        `/output/space/${spaceId}`,
      );
      return data.data.outputs;
    },
    enabled: enabled && !!spaceId,
    staleTime: 30000,
    refetchInterval,
    retry: false,
  });
};

/** Ask for everyone of a take in one video (or to make it again). */
export const useCreateCombined = (spaceId: string) => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: { recordingSessionId: string } & CombinedOptions) =>
      api.post("/output/composite", body),
    onSuccess: () =>
      queryClient.invalidateQueries({ queryKey: ["final-outputs", spaceId] }),
  });
};

/**
 * Request a download URL for an output in a given format. Returns the parsed
 * response: `ready: true` with a `url`, or `ready: false` while a transcode is
 * preparing (poll again shortly).
 */
export async function fetchDownloadUrl(
  outputId: string,
  format: DownloadFormat,
  disposition: "inline" | "attachment" = "attachment",
): Promise<DownloadUrlResponse["data"]> {
  const { data } = await api.get<DownloadUrlResponse>(
    `/output/${outputId}/download`,
    {
      params: { format, disposition },
      validateStatus: (s) => s === 200 || s === 202,
    },
  );
  return data.data;
}

/**
 * Cached inline (playback) URL for an output. Presigned URLs stay valid for a
 * while, so we hold them long enough that navigating away and back reuses the
 * same URL - letting the browser serve the thumbnail from its HTTP cache instead
 * of re-fetching and re-downloading every visit.
 */
export const useInlineOutputUrl = (
  outputId: string,
  format: DownloadFormat = "webm",
  enabled: boolean = true,
  /** Changes when the file behind the output does (a combined video made again). */
  fileKey?: string | null,
) => {
  return useQuery({
    queryKey: ["output-url", outputId, format, fileKey ?? null],
    queryFn: async () => {
      const res = await fetchDownloadUrl(outputId, format, "inline");
      return res.url ?? null;
    },
    enabled: enabled && !!outputId,
    staleTime: 1000 * 60 * 10,
    gcTime: 1000 * 60 * 30,
    retry: false,
  });
};
