/**
 * Settings - sectioned: Profile, Appearance, Livestreaming, Recording (the
 * last shared with the in-call settings dialog).
 *
 * Everything shown comes from the server. Profile edits (name and avatar) and
 * the recording preference use optimistic updates so the UI reacts
 * instantly and rolls back on failure. Email is the SSO login identity and is
 * read-only here. Secrets (stream keys) are never shown back - only masked.
 */

import { isAxiosError } from "axios";
import {
  Check,
  Loader2,
  Lock,
  Monitor,
  Moon,
  Palette,
  Radio,
  Sun,
  Upload,
  User as UserIcon,
  Video,
} from "lucide-react";
import { useTheme } from "next-themes";
import { useEffect, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { toast } from "@/lib/toast";
import { cn } from "@/lib/utils";
import { useGetMe } from "@/hooks/useUserQuery";
import RecordingSettings from "@/components/settings/RecordingSettings";
import StreamDestinations from "@/components/settings/StreamDestinations";
import {
  useRemoveAvatar,
  useUpdateProfile,
  useUploadAvatar,
} from "@/hooks/useProfile";

type SectionId = "profile" | "appearance" | "streaming" | "recording";

const SECTIONS: { id: SectionId; label: string; icon: typeof UserIcon }[] = [
  { id: "profile", label: "Profile", icon: UserIcon },
  { id: "appearance", label: "Appearance", icon: Palette },
  { id: "streaming", label: "Livestreaming", icon: Radio },
  { id: "recording", label: "Recording", icon: Video },
];

// A small accessible on/off switch.
const Avatar = ({
  src,
  name,
  size = 64,
}: {
  src?: string | null;
  name?: string;
  size?: number;
}) => {
  const initials = (name || "U")
    .split(" ")
    .map((part) => part[0])
    .filter(Boolean)
    .slice(0, 2)
    .join("")
    .toUpperCase();

  return (
    <span
      className="flex items-center justify-center overflow-hidden rounded-full bg-muted text-lg font-semibold text-foreground ring-1 ring-border/50"
      style={{
        width: size,
        height: size,
      }}
    >
      {src ? (
        <img
          src={src}
          alt={name || "Avatar"}
          className="size-full object-cover"
        />
      ) : (
        <span>{initials}</span>
      )}
    </span>
  );
};

// PROFILE ---------------------------------------------------------------------

const ProfileSection = () => {
  const { data: user, isLoading } = useGetMe();
  const updateProfile = useUpdateProfile();
  const uploadAvatar = useUploadAvatar();
  const removeAvatar = useRemoveAvatar();
  const fileInputRef = useRef<HTMLInputElement>(null);

  const [name, setName] = useState("");

  // Seed local state from the server once it arrives / changes.
  useEffect(() => {
    if (user?.name !== undefined) setName(user.name ?? "");
  }, [user?.name]);

  const nameDirty = user ? name.trim() !== (user.name ?? "") : false;

  const saveName = () => {
    if (!nameDirty || !name.trim()) return;
    updateProfile.mutate(
      { name: name.trim() },
      { onError: () => toast.error("Couldn't update your name.") },
    );
  };

  const onFilePicked = (event: React.ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    if (file.size > 5 * 1024 * 1024) {
      toast.error("Avatar must be under 5 MB.");
      return;
    }
    uploadAvatar.mutate(file, {
      onError: (error) => {
        const message =
          isAxiosError(error) && error.response?.data?.message
            ? (error.response.data.message as string)
            : "Couldn't upload that image.";
        toast.error(message);
      },
    });
  };

  if (isLoading) {
    return (
      <div className="flex flex-col gap-4">
        <div className="h-28 animate-pulse rounded-xl bg-muted" />
        <div className="h-40 animate-pulse rounded-xl bg-muted" />
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-6">
      <div>
        <h2 className="text-base font-semibold text-foreground">Profile</h2>
        <p className="mt-0.5 text-sm text-fg-muted">
          How you appear to others in calls and shared recordings.
        </p>
      </div>

      {/* Avatar */}
      <div className="flex flex-wrap items-center gap-4 rounded-xl border border-border/50 bg-primary p-4">
        <button
          type="button"
          onClick={() => fileInputRef.current?.click()}
          disabled={uploadAvatar.isPending}
          aria-label="Change avatar"
          className="group relative shrink-0 cursor-pointer rounded-full disabled:cursor-wait"
        >
          <Avatar src={user?.avatar} name={user?.name} size={64} />
          <span className="absolute inset-0 flex items-center justify-center rounded-full bg-black/50 text-white opacity-0 transition-opacity group-hover:opacity-100 group-disabled:opacity-100">
            {uploadAvatar.isPending ? (
              <Loader2 className="size-5 animate-spin" />
            ) : (
              <Upload className="size-5" />
            )}
          </span>
        </button>
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-semibold text-foreground">
            {user?.name || "Your name"}
          </p>
          <p className="truncate text-xs text-fg-subtle">{user?.email}</p>
          <p className="mt-1.5 text-xs text-fg-subtle">
            PNG, JPEG, WebP, or GIF. Up to 5 MB.
          </p>
        </div>
        <div className="flex gap-2">
          {user?.avatar && (
            <button
              type="button"
              onClick={() =>
                removeAvatar.mutate(undefined, {
                  onError: () => toast.error("Couldn't remove your avatar."),
                })
              }
              disabled={removeAvatar.isPending}
              className="h-9 cursor-pointer rounded-lg bg-danger/10 px-3 text-sm font-medium text-danger transition-colors hover:bg-danger/15 disabled:opacity-50"
            >
              Remove
            </button>
          )}
          <button
            type="button"
            onClick={() => fileInputRef.current?.click()}
            disabled={uploadAvatar.isPending}
            className="flex h-9 cursor-pointer items-center gap-1.5 rounded-lg bg-muted px-3 text-sm font-medium text-foreground transition-opacity hover:opacity-80 disabled:opacity-50"
          >
            {uploadAvatar.isPending ? "Uploading…" : "Upload new"}
          </button>
        </div>
        <input
          ref={fileInputRef}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          onChange={onFilePicked}
          className="hidden"
        />
      </div>

      {/* Details */}
      <div className="divide-y divide-border/50 rounded-xl border border-border/50 bg-primary">
        <div className="flex flex-col gap-3 p-4 sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0">
            <p className="text-sm font-medium text-foreground">Name</p>
            <p className="mt-0.5 text-xs text-fg-subtle">
              Shown on your calls and recordings.
            </p>
          </div>
          <div className="flex gap-2 sm:w-80">
            <input
              type="text"
              value={name}
              maxLength={60}
              onChange={(event) => setName(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") saveName();
              }}
              aria-label="Name"
              className="h-9 min-w-0 flex-1 rounded-lg border border-border/50 bg-background px-3 text-sm text-foreground outline-none transition-colors focus:border-fg-faint"
            />
            {nameDirty && (
              <button
                type="button"
                onClick={saveName}
                disabled={updateProfile.isPending || !name.trim()}
                className="h-9 cursor-pointer rounded-lg bg-brand px-3.5 text-sm font-medium text-white transition-opacity hover:opacity-90 disabled:opacity-50"
              >
                Save
              </button>
            )}
          </div>
        </div>

        <div className="flex flex-col gap-3 p-4 sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0">
            <p className="text-sm font-medium text-foreground">Email</p>
            <p className="mt-0.5 text-xs text-fg-subtle">
              Your sign-in email. It can't be changed here.
            </p>
          </div>
          <div className="flex h-9 items-center gap-2 rounded-lg border border-border/50 bg-muted/50 px-3 text-sm text-fg-muted sm:w-80">
            <Lock className="size-3.5 shrink-0" />
            <span className="min-w-0 truncate">{user?.email}</span>
          </div>
        </div>
      </div>
    </div>
  );
};

// APPEARANCE ------------------------------------------------------------------

/** Fixed light/dark mock so each card shows its theme regardless of the active one. */
const ThemePreview = ({ id }: { id: string }) => {
  if (id === "system") {
    return (
      <div className="relative h-24 overflow-hidden rounded-md border border-border">
        <div className="absolute inset-0 flex">
          <div className="flex-1 bg-white" />
          <div className="flex-1 bg-neutral-900" />
        </div>
        <div className="absolute left-2 top-2 h-1.5 w-8 rounded-full bg-neutral-300" />
        <div className="absolute right-2 top-2 h-1.5 w-8 rounded-full bg-neutral-600" />
        <div className="absolute bottom-2 left-2 size-3 rounded-full bg-brand" />
        <div className="absolute bottom-2 right-2 size-3 rounded-full bg-brand" />
      </div>
    );
  }

  const dark = id === "dark";
  return (
    <div
      className={cn(
        "relative h-24 overflow-hidden rounded-md border",
        dark
          ? "border-neutral-700 bg-neutral-900"
          : "border-neutral-200 bg-white",
      )}
    >
      <div
        className={cn(
          "absolute left-2 top-2 h-1.5 w-10 rounded-full",
          dark ? "bg-neutral-600" : "bg-neutral-300",
        )}
      />
      <div
        className={cn(
          "absolute left-2 top-5 h-1.5 w-6 rounded-full",
          dark ? "bg-neutral-700" : "bg-neutral-200",
        )}
      />
      <div className="absolute bottom-2 left-2 size-3 rounded-full bg-brand" />
    </div>
  );
};

const AppearanceSection = () => {
  const { theme, resolvedTheme, setTheme } = useTheme();

  const activeTheme = theme === "system" ? "system" : resolvedTheme;
  const themeOptions: { id: string; label: string; icon: typeof Sun }[] = [
    { id: "light", label: "Light", icon: Sun },
    { id: "dark", label: "Dark", icon: Moon },
    { id: "system", label: "System", icon: Monitor },
  ];

  return (
    <div className="flex flex-col gap-6">
      <div>
        <h2 className="text-base font-semibold text-foreground">Appearance</h2>
        <p className="mt-0.5 text-sm text-fg-muted">
          Choose how CasaTune looks. System follows your device setting.
        </p>
      </div>

      {/* Theme */}
      <div className="rounded-xl border border-border/50 bg-primary p-4">
        <p className="text-sm font-medium text-foreground">Theme</p>
        <div className="mt-3 grid grid-cols-3 gap-3">
          {themeOptions.map(({ id, label, icon: Icon }) => {
            const selected = activeTheme === id;
            return (
              <button
                key={id}
                type="button"
                onClick={() => setTheme(id)}
                aria-pressed={selected}
                className={cn(
                  "flex cursor-pointer flex-col gap-2.5 rounded-lg border bg-background p-2 text-left transition-colors",
                  selected
                    ? "border-brand ring-1 ring-brand"
                    : "border-border/50 hover:border-fg-faint",
                )}
              >
                <ThemePreview id={id} />
                <div className="flex items-center justify-between px-1 pb-0.5">
                  <span className="flex items-center gap-1.5 text-sm font-medium text-foreground">
                    <Icon size={14} />
                    {label}
                  </span>
                  <span
                    className={cn(
                      "flex size-4 shrink-0 items-center justify-center rounded-full border transition-colors",
                      selected
                        ? "border-brand bg-brand text-white"
                        : "border-border",
                    )}
                  >
                    {selected && <Check size={11} strokeWidth={3} />}
                  </span>
                </div>
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
};

// RECORDING -------------------------------------------------------------------

// PAGE ------------------------------------------------------------------------

const DashboardSettingsPage = () => {
  // `?section=streaming` deep-links straight to a section (e.g. from Go live).
  const [searchParams] = useSearchParams();
  const requestedSection = searchParams.get("section");
  const [section, setSection] = useState<SectionId>("profile");

  useEffect(() => {
    if (SECTIONS.some(({ id }) => id === requestedSection)) {
      setSection(requestedSection as SectionId);
    }
  }, [requestedSection]);

  return (
    <div className="mx-auto flex w-full max-w-4xl flex-col gap-6 pt-6 md:pt-8">
      <div>
        <h1 className="text-xl font-semibold text-foreground">Settings</h1>
        <p className="text-sm text-fg-muted">
          Manage your profile, livestream destinations and recording preferences.
        </p>
      </div>

      <div className="flex flex-col gap-6 md:flex-row">
        {/* Section nav */}
        <nav className="flex shrink-0 gap-1 overflow-x-auto md:w-48 md:flex-col">
          {SECTIONS.map(({ id, label, icon: Icon }) => (
            <button
              key={id}
              type="button"
              onClick={() => setSection(id)}
              className={cn(
                "flex items-center gap-2 whitespace-nowrap rounded-md px-3 py-2 text-sm font-medium transition-colors",
                section === id
                  ? "bg-muted text-foreground"
                  : "text-fg-muted hover:bg-muted hover:text-foreground",
              )}
            >
              <Icon className="size-4" />
              {label}
            </button>
          ))}
        </nav>

        {/* Section content */}
        <div className="min-w-0 flex-1">
          {section === "profile" && <ProfileSection />}
          {section === "appearance" && <AppearanceSection />}
          {section === "streaming" && (
            <div className="flex flex-col gap-6">
              <div>
                <h2 className="text-base font-semibold text-foreground">
                  Livestreaming
                </h2>
                <p className="mt-0.5 text-sm text-fg-muted">
                  Where your shows go live. Pick one or more of these when you
                  press Go live in a studio. Stream keys are encrypted and never
                  shown again.
                </p>
              </div>
              <StreamDestinations />
            </div>
          )}
          {section === "recording" && (
            <div className="flex flex-col gap-6">
              <div>
                <h2 className="text-base font-semibold text-foreground">
                  Recording
                </h2>
                <p className="mt-0.5 text-sm text-fg-muted">
                  How your recordings are captured. Applies to calls you host.
                </p>
              </div>
              <RecordingSettings />
            </div>
          )}
        </div>
      </div>
    </div>
  );
};

export default DashboardSettingsPage;
