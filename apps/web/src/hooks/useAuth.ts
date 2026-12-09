import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";

import api from "@/lib/axiosInstance";
import {
  isDesktop,
  openExternal,
  serverOrigin,
  setDesktopToken,
} from "@/lib/desktop";

export type SsoProvider = "google" | "microsoft";

export function useAuth() {
  const queryClient = useQueryClient();
  const navigate = useNavigate();

  /** Start company SSO. Web: full-page redirect. Desktop: system browser. */
  const loginWithSso = async (provider: SsoProvider, returnTo = "/dashboard/home") => {
    if (isDesktop()) {
      const url = `${serverOrigin()}/api/auth/login?provider=${provider}&client=desktop`;
      await openExternal(url);
      return;
    }
    const params = new URLSearchParams({ provider, return_to: returnTo });
    window.location.assign(`${serverOrigin()}/api/auth/login?${params}`);
  };

  /** Desktop only: exchange the one-time code from the deep link for a token. */
  const completeDesktopLogin = async (code: string) => {
    const res = await api.post<{ token: string }>("/auth/desktop/exchange", {
      code,
    });
    setDesktopToken(res.data.token);
    await queryClient.invalidateQueries();
    navigate("/dashboard/home", { replace: true });
  };

  const logout = async () => {
    navigate("/", { replace: true });
    try {
      await api.post("/auth/logout");
    } finally {
      setDesktopToken(null);
      queryClient.clear();
    }
  };

  return { loginWithSso, completeDesktopLogin, logout };
}
