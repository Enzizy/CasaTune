import { useRef, useState } from "react";
import { CalendarClock, Megaphone } from "lucide-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/shared/ui/dropdown-menu";

export type AddKind = "session" | "post";

const OPTIONS = [
  { kind: "session", label: "Session", Icon: CalendarClock },
  { kind: "post", label: "Social post", Icon: Megaphone },
] as const;

/** What can be put on the calendar. `children` is the button that opens it. */
const AddMenu = ({
  onPick,
  children,
}: {
  onPick: (kind: AddKind) => void;
  children: React.ReactNode;
}) => {
  const picked = useRef<AddKind | null>(null);
  const [open, setOpen] = useState(false);
  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      {/* Open on click, not on press: on the calendar the trigger covers a
          whole day, and swiping to scroll must not open it. */}
      <DropdownMenuTrigger
        asChild
        onPointerDown={(event) => event.preventDefault()}
        onClick={() => setOpen((current) => !current)}
      >
        {children}
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        sideOffset={6}
        className="w-44 rounded-xl border-border/50 bg-primary p-1"
        // Open the dialog once the menu is gone, or the menu takes the focus
        // back from the dialog's title field.
        onCloseAutoFocus={(event) => {
          if (!picked.current) return;
          event.preventDefault();
          onPick(picked.current);
          picked.current = null;
        }}
      >
        {OPTIONS.map(({ kind, label, Icon }) => (
          <DropdownMenuItem
            key={kind}
            onSelect={() => {
              picked.current = kind;
            }}
            className="cursor-pointer gap-2.5 rounded-lg px-2.5 py-2 text-sm text-foreground focus:bg-muted"
          >
            <Icon size={16} />
            {label}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
};

export default AddMenu;
