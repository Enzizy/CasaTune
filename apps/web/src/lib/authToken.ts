import { getDesktopToken } from "@/lib/desktop";

type AuthTokenGetter = () => Promise<string | null>;

// The web app authenticates with an HttpOnly cookie, so by default there is no
// token to attach. The desktop app returns its bearer token here.
let authTokenGetter: AuthTokenGetter = async () => getDesktopToken();

export const setAuthTokenGetter = (getter: AuthTokenGetter) => {
  authTokenGetter = getter;
};

export const getAuthToken = async (): Promise<string | null> =>
  authTokenGetter();
