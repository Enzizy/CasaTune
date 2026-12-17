import type { WebinarState } from "@/hooks/useWebinars";

const LOOKS: Record<WebinarState, { label: string; className: string }> = {
  DRAFT: { label: "Needs a video", className: "bg-warning/10 text-warning ring-warning/25" },
  UPCOMING: { label: "Upcoming", className: "bg-info/10 text-info ring-info/25" },
  LIVE: { label: "Live", className: "bg-red-600 text-white ring-red-600" },
  WATCH: { label: "Available", className: "bg-success/10 text-success ring-success/25" },
  ENDED: { label: "Ended", className: "bg-muted text-fg-muted ring-border" },
  CANCELLED: { label: "Cancelled", className: "bg-muted text-fg-muted ring-border" },
};

const WebinarStateBadge = ({ state }: { state: WebinarState }) => (
  <span
    className={`shrink-0 rounded-md px-2 py-0.5 text-xs font-medium ring-1 ${LOOKS[state].className}`}
  >
    {LOOKS[state].label}
  </span>
);

export default WebinarStateBadge;
