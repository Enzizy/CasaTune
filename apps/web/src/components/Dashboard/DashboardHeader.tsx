import { GoSidebarCollapse, GoSidebarExpand } from "react-icons/go";
import CommandMenu from "./CommandMenu";

interface DashboardHeaderProps {
  onToggleSidebar: () => void;
  isSidebarOpen: boolean;
}

const DashboardHeader = ({
  onToggleSidebar,
  isSidebarOpen,
}: DashboardHeaderProps) => {
  return (
    <header className="relative flex h-14 shrink-0 items-center justify-between border-b border-border pl-2 pr-4">
      <button
        type="button"
        title={isSidebarOpen ? "Close sidebar" : "Open sidebar"}
        onClick={onToggleSidebar}
        className="flex size-9 items-center justify-center rounded-md text-foreground transition-colors hover:bg-muted cursor-pointer"
      >
        {isSidebarOpen ? (
          <GoSidebarExpand size={20} />
        ) : (
          <GoSidebarCollapse size={20} />
        )}
      </button>

      <div className="absolute left-1/2 -translate-x-1/2 max-md:static max-md:ml-auto max-md:mr-2 max-md:translate-x-0">
        <CommandMenu />
      </div>

      <div className="size-9" />
    </header>
  );
};

export default DashboardHeader;
