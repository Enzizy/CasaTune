/**
 * Features whose server side isn't built yet. They stay out of the app until
 * it is, so nothing looks finished and then fails. Flip one to true once its
 * endpoints exist (see docs/ROADMAP.md).
 */
export const FEATURES = {
  /** Screen recorder page, its library section and calendar entries. */
  screenRecorder: false,
  /** "Upload video" in the recordings library. */
  videoUpload: false,
  /** Public share links and comments on recordings. */
  shareLinks: false,
} as const;
