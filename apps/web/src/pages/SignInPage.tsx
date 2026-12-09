import { useEffect, useRef, useState } from "react";
import { Navigate, useSearchParams } from "react-router-dom";
import { FcGoogle } from "react-icons/fc";
import { FaMicrosoft } from "react-icons/fa";

import AppLoader from "@/components/shared/AppLoader";
import PageTitle from "@/components/shared/PageTitle";
import { useAuth, type SsoProvider } from "@/hooks/useAuth";
import { isDesktop, onDeepLink } from "@/lib/desktop";
import { useSession } from "@/lib/session";

const PROVIDER_LABEL: Record<SsoProvider, string> = {
  google: "Continue with Google",
  microsoft: "Continue with Microsoft",
};

const ERRORS: Record<string, string> = {
  domain_not_allowed: "That account isn't part of an allowed company domain.",
  sso_failed: "Sign-in didn't complete. Please try again.",
};

/** CasaTune's front door: company SSO only, no public sign-up. */
const SignInPage = () => {
  const { isLoaded, isSignedIn, providers } = useSession();
  const { loginWithSso, completeDesktopLogin } = useAuth();
  const [params] = useSearchParams();
  const [waitingForBrowser, setWaitingForBrowser] = useState(false);
  const error = params.get("error");
  const completeRef = useRef(completeDesktopLogin);
  completeRef.current = completeDesktopLogin;

  // Desktop: the system browser finishes SSO and hands back a deep link.
  useEffect(() => {
    let unlisten = () => {};
    void onDeepLink((url) => {
      const code = new URL(url).searchParams.get("code");
      if (code) void completeRef.current(code);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten();
  }, []);

  if (!isLoaded) return <AppLoader message="Loading..." />;
  if (isSignedIn) return <Navigate to="/dashboard/home" replace />;

  const available = (["google", "microsoft"] as SsoProvider[]).filter((p) =>
    providers.includes(p),
  );

  return (
    <main className="flex min-h-screen w-full items-center justify-center bg-background p-6 text-foreground">
      <PageTitle title="Sign in" />
      <div className="w-full max-w-sm rounded-xl border border-border bg-secondary p-8">
        <div className="mb-8 flex items-center gap-3">
          <img src="/logo/logo-light.svg" alt="" className="size-8 dark:hidden" />
          <img src="/logo/logo-dark.svg" alt="" className="hidden size-8 dark:block" />
          <span className="text-xl font-bold tracking-wide">CasaTune</span>
        </div>
        <h1 className="mb-1 text-lg font-semibold">Sign in to the studio</h1>
        <p className="mb-6 text-sm text-fg-muted">
          Use your company account to record, stream and manage your shows.
        </p>

        {error && (
          <p className="mb-4 rounded-md border border-danger/30 bg-danger/10 p-3 text-sm text-danger">
            {ERRORS[error] ?? ERRORS.sso_failed}
          </p>
        )}

        <div className="flex flex-col gap-2">
          {available.map((provider) => (
            <button
              key={provider}
              type="button"
              onClick={() => {
                if (isDesktop()) setWaitingForBrowser(true);
                void loginWithSso(provider);
              }}
              className="flex h-11 cursor-pointer items-center justify-center gap-3 rounded-md border border-border bg-background text-sm font-medium transition-colors hover:bg-muted"
            >
              {provider === "google" ? (
                <FcGoogle size={18} />
              ) : (
                <FaMicrosoft size={16} className="text-[#00a4ef]" />
              )}
              {PROVIDER_LABEL[provider]}
            </button>
          ))}
          {available.length === 0 && (
            <p className="text-sm text-fg-muted">
              No sign-in provider is configured on the server yet. Set the
              Google or Microsoft SSO variables in the server's environment.
            </p>
          )}
        </div>

        {waitingForBrowser && (
          <p className="mt-4 text-center text-xs text-fg-muted">
            Finish signing in in your browser. CasaTune will pick it up
            automatically.
          </p>
        )}
      </div>
    </main>
  );
};

export default SignInPage;
