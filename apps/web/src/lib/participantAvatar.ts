import type { Participant } from "livekit-client";

/** Profile picture URL for a LiveKit participant ("" when there isn't one). */
export const getParticipantAvatar = (participant: Participant) => {
  if (participant.attributes.avatar) {
    return participant.attributes.avatar;
  }

  if (!participant.metadata) {
    return "";
  }

  try {
    const metadata = JSON.parse(participant.metadata) as { avatar?: unknown };
    return typeof metadata.avatar === "string" ? metadata.avatar : "";
  } catch {
    return "";
  }
};
