/**
 * Planned social posts. CasaTune doesn't publish them: they sit on the
 * calendar, and the server emails a reminder when it's time.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import api from "@/lib/axiosInstance";

export const POST_PLATFORMS = {
  YOUTUBE: "YouTube",
  FACEBOOK: "Facebook",
  INSTAGRAM: "Instagram",
  TIKTOK: "TikTok",
  X: "X",
  LINKEDIN: "LinkedIn",
} as const;

export type PostPlatform = keyof typeof POST_PLATFORMS;

export interface PlannedPost {
  id: string;
  title: string;
  caption: string;
  platforms: PostPlatform[];
  postAt: string;
  postedAt: string | null;
  /** When the reminder email went out. */
  remindedAt: string | null;
}

export interface PostInput {
  title: string;
  caption: string;
  platforms: PostPlatform[];
  postAt: string;
}

const POSTS_KEY = ["posts"] as const;

export const usePosts = () =>
  useQuery({
    queryKey: POSTS_KEY,
    queryFn: async () => {
      const { data } = await api.get<{ data: PlannedPost[] }>("/post");
      return data.data;
    },
    staleTime: 30_000,
  });

const usePostMutation = <T>(mutationFn: (input: T) => Promise<unknown>) => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: POSTS_KEY }),
  });
};

export const useCreatePost = () =>
  usePostMutation((input: PostInput) => api.post("/post", input));

/** Fields left out stay as they are. */
export const useUpdatePost = () =>
  usePostMutation(
    ({ id, ...input }: Partial<PostInput> & { id: string; posted?: boolean }) =>
      api.patch(`/post/${id}`, input),
  );

export const useDeletePost = () =>
  usePostMutation((id: string) => api.delete(`/post/${id}`));
