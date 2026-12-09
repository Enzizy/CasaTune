/**
 * Desktop (Tauri) integration.
 *
 * In the desktop app the UI is served from the app bundle, so it is a different
 * origin from the CasaTune server and can't use the web session cookie. Sign-in
 * runs in the system browser (Google and Microsoft block embedded webviews);
 * the server then redirects to `casatune://auth/callback?code=...`, the Rust
 * side forwards that URL here, and we swap the one-time code for a bearer token.
 */

const TOKEN_KEY = "casatune:desktop-token";

export const isDesktop = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const getDesktopToken = (): string | null =>
  isDesktop() ? localStorage.getItem(TOKEN_KEY) : null;

export const setDesktopToken = (token: string | null) => {
  if (token) localStorage.setItem(TOKEN_KEY, token);
  else localStorage.removeItem(TOKEN_KEY);
};

/** The server origin, e.g. https://casatune.example.com (no trailing /api). */
export const serverOrigin = (): string => {
  const api = import.meta.env.VITE_API_URL as string | undefined;
  if (api) return api.replace(/\/api\/?$/, "");
  return window.location.origin;
};

type TauriCore = {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
};
type TauriEvent = {
  listen: <T>(
    event: string,
    handler: (e: { payload: T }) => void,
  ) => Promise<() => void>;
};

const tauri = () =>
  (window as unknown as { __TAURI__?: { core: TauriCore; event: TauriEvent } })
    .__TAURI__;

/** Open a URL in the user's default browser (desktop only). */
export const openExternal = async (url: string) => {
  const t = tauri();
  if (t) await t.core.invoke("open_external", { url });
  else window.open(url, "_blank", "noopener");
};

/** Subscribe to `casatune://` deep links forwarded by the desktop shell. */
export const onDeepLink = async (
  handler: (url: string) => void,
): Promise<() => void> => {
  const t = tauri();
  if (!t) return () => {};
  return t.event.listen<string>("deep-link", (e) => handler(e.payload));
};
