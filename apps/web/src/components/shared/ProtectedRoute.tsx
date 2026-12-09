import AppLoader from "@/components/shared/AppLoader";
import { useGetMe } from "@/hooks/useUserQuery";
import { useSession } from "@/lib/session";
import { useEffect } from "react";
import { useNavigate } from "react-router-dom";

export default function ProtectedRoute({ children }: { children: React.ReactNode }) {
  const { isLoaded, isSignedIn } = useSession();
  const { data: user, isLoading } = useGetMe();
  const navigate = useNavigate();

  const pending = !isLoaded || (isSignedIn && isLoading);

  useEffect(() => {
    if (!pending && (!isSignedIn || !user)) {
      navigate("/", { replace: true });
    }
  }, [pending, isSignedIn, user, navigate]);

  if (pending) {
    return <AppLoader message="Authenticating..." />;
  }

  if (!user) {
    return null;
  }

  return <>{children}</>;
}
