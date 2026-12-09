import { ThemeProvider } from "@/components/shared/ThemeProvider";
import { QueryProvider } from "@/utils/QueryProvider";
import { ToastHost } from "@/lib/toast";

export function AppProviders({ children }: { children: React.ReactNode }) {
  return (
    <ThemeProvider
      attribute="class"
      defaultTheme="system"
      enableSystem
      disableTransitionOnChange
    >
      <QueryProvider>
        {children}
        <ToastHost />
      </QueryProvider>
    </ThemeProvider>
  );
}
