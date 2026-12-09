/**
 * CasaTune session state.
 *
 * The web app signs in through company SSO handled by the CasaTune server,
 * which sets an HttpOnly session cookie. The desktop app (Tauri) can't share
 * that cookie, so it holds a bearer token instead (see lib/desktop.ts).
 *
 * `useSession()` mirrors the `{ isLoaded, isSignedIn }` shape the rest of the
 * app already reads, so components don't care which client they run in.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import api from "@/lib/axiosInstance";

export const SESSION_QUERY_KEY = ["auth-session"] as const;

export type SessionInfo = {
  signedIn: boolean;
  /** SSO providers the server has configured, e.g. ["google", "microsoft"]. */
  providers: string[];
  /** The server can send email (SMTP set up); otherwise hide email invites. */
  emailInvites?: boolean;
};

export function useSession() {
  const { data, isLoading } = useQuery({
    queryKey: SESSION_QUERY_KEY,
    queryFn: async (): Promise<SessionInfo> => {
      const res = await api.get<SessionInfo>("/auth/session");
      return res.data;
    },
    staleTime: 60_000,
    retry: 1,
  });

  return {
    isLoaded: !isLoading,
    isSignedIn: data?.signedIn === true,
    providers: data?.providers ?? [],
    emailInvites: data?.emailInvites === true,
  };
}

export function useRefreshSession() {
  const queryClient = useQueryClient();
  return () => queryClient.invalidateQueries({ queryKey: SESSION_QUERY_KEY });
}
