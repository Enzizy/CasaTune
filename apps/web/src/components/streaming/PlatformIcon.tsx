import { FaFacebook, FaTwitch, FaYoutube } from "react-icons/fa";
import { MdOutlineSettingsInputAntenna } from "react-icons/md";

import type { StreamPlatform } from "@/hooks/useStreaming";
import { cn } from "@/lib/utils";

const ICONS = {
  YOUTUBE: { Icon: FaYoutube, color: "text-[#ff0033]" },
  FACEBOOK: { Icon: FaFacebook, color: "text-[#0866ff]" },
  TWITCH: { Icon: FaTwitch, color: "text-[#9146ff]" },
  CUSTOM: { Icon: MdOutlineSettingsInputAntenna, color: "text-fg-muted" },
} as const;

/** Brand mark for a stream platform, in its brand color. */
const PlatformIcon = ({
  platform,
  size = 16,
  className,
}: {
  platform: StreamPlatform;
  size?: number;
  className?: string;
}) => {
  const { Icon, color } = ICONS[platform];
  return <Icon size={size} className={cn("shrink-0", color, className)} aria-hidden />;
};

export default PlatformIcon;
