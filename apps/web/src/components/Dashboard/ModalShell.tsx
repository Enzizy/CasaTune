import { useCallback, useEffect, useRef, useState } from "react";
import { X } from "lucide-react";

const CLOSE_ANIMATION_MS = 150;

interface ModalShellProps {
  /** Small line at the top saying what this dialog is for. */
  label: string;
  /** "side" is a full-height panel on the right, with the label as its title;
   *  its content lays itself out in a column. */
  variant?: "center" | "side";
  onClose: () => void;
  /** `close` plays the closing animation, then calls `onClose`. */
  children: (close: () => void) => React.ReactNode;
}

/** Backdrop and card of the calendar's dialogs; mount it to open. */
const ModalShell = ({
  label,
  variant = "center",
  onClose,
  children,
}: ModalShellProps) => {
  const isSide = variant === "side";
  // Closing plays the scale-down first, then tells the parent to unmount.
  const [isClosing, setIsClosing] = useState(false);
  const close = useCallback(() => setIsClosing(true), []);
  const onCloseRef = useRef(onClose);
  useEffect(() => {
    onCloseRef.current = onClose;
  });
  useEffect(() => {
    if (!isClosing) return;
    const timer = window.setTimeout(
      () => onCloseRef.current(),
      CLOSE_ANIMATION_MS,
    );
    return () => window.clearTimeout(timer);
  }, [isClosing]);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [close]);

  return (
    <>
      <button
        type="button"
        aria-label={`Close: ${label}`}
        onClick={close}
        className={`fixed inset-0 z-[100] cursor-default bg-background/60 backdrop-blur-sm duration-150 ${
          isClosing ? "animate-out fade-out-0" : "animate-in fade-in-0"
        }`}
        style={isClosing ? { animationFillMode: "forwards" } : undefined}
      />
      <div
        role="dialog"
        aria-label={label}
        className={`fixed z-[110] ${
          isSide
            ? "inset-y-0 right-0 w-[min(560px,100%)]"
            : "left-1/2 top-1/2 w-[min(520px,calc(100%-1.5rem))] -translate-x-1/2 -translate-y-1/2"
        }`}
      >
        <div
          className={`border-border/50 bg-[#f9f9fb] dark:bg-[#0f0f11] duration-150 ${
            isSide
              ? `flex h-full flex-col border-l ${
                  isClosing
                    ? "animate-out slide-out-to-right"
                    : "animate-in slide-in-from-right"
                }`
              : `rounded-2xl border ${
                  isClosing
                    ? "animate-out fade-out-0 zoom-out-95"
                    : "animate-in fade-in-0 zoom-in-95"
                }`
          }`}
          style={isClosing ? { animationFillMode: "forwards" } : undefined}
        >
          <div
            className={`flex shrink-0 items-center justify-between gap-3 px-5 ${isSide ? "py-5 sm:px-7" : "pt-4"}`}
          >
            {isSide ? (
              <h2 className="text-xl font-semibold text-foreground">{label}</h2>
            ) : (
              <span className="text-xs font-medium text-fg-subtle">{label}</span>
            )}
            <button
              type="button"
              onClick={close}
              aria-label="Close"
              className="flex size-7 items-center justify-center rounded-full bg-muted text-fg-muted transition-colors hover:text-foreground cursor-pointer"
            >
              <X size={14} />
            </button>
          </div>
          {children(close)}
        </div>
      </div>
    </>
  );
};

export default ModalShell;
