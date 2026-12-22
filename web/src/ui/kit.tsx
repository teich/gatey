import { useEffect, useId, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { ChevronLeft, X } from "lucide-react";

const THEME_COLORS = { light: "#f4f4f8", dark: "#0c0a1c", open: "#ff3d9a" };

/**
 * Marks the document as showing the resident theme and, when `gateOpen` is set,
 * switches every colour variable to the "gate open" set. Also keeps the browser's
 * own chrome (theme-color) in step. Cleans up on unmount so the admin console,
 * which has its own colours, is unaffected.
 */
export function useShellChrome(gateOpen = false) {
  useEffect(() => {
    const root = document.documentElement;
    root.dataset.shell = "gatey";
    return () => {
      delete root.dataset.shell;
    };
  }, []);

  useEffect(() => {
    const root = document.documentElement;
    const dark = window.matchMedia("(prefers-color-scheme: dark)");
    let meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
    if (!meta) {
      meta = document.createElement("meta");
      meta.name = "theme-color";
      document.head.appendChild(meta);
    }
    const apply = () => {
      meta.content = gateOpen ? THEME_COLORS.open : dark.matches ? THEME_COLORS.dark : THEME_COLORS.light;
    };
    if (gateOpen) root.dataset.gate = "open";
    else delete root.dataset.gate;
    apply();
    dark.addEventListener("change", apply);
    return () => {
      dark.removeEventListener("change", apply);
      delete root.dataset.gate;
    };
  }, [gateOpen]);
}

/** Full-height column, centred on wide screens, clear of the phone's safe areas. */
export function Screen({ children }: { children: ReactNode }) {
  return (
    <div className="shell min-h-dvh">
      <div className="mx-auto flex min-h-dvh w-full max-w-md flex-col pt-[max(env(safe-area-inset-top),12px)]">
        {children}
      </div>
    </div>
  );
}

export function Wordmark() {
  const bars = ["#ff3d9a", "#ff8a3d", "#2ccbea", "#7a5cff"];
  return (
    <div className="flex items-center gap-2.5">
      <div aria-hidden="true" className="flex -skew-x-[18deg] gap-[3px]">
        {bars.map((color) => (
          <span key={color} className="wordmark-bar h-[13px] w-1" style={{ background: color }} />
        ))}
      </div>
      <span className="font-display text-[13px] tracking-[0.14em]">GATEY</span>
    </div>
  );
}

export function BackLink({ to, children }: { to: string; children: ReactNode }) {
  return (
    <header className="flex h-11 items-center px-4">
      <Link to={to} className="-ml-1 flex h-11 items-center gap-0.5 pr-3 text-[17px] font-medium">
        <ChevronLeft aria-hidden="true" className="size-[22px] text-action" />
        {children}
      </Link>
    </header>
  );
}

type ButtonLook = "solid" | "outline";
type ButtonSize = "lg" | "md";

function pillClass(look: ButtonLook, size: ButtonSize, extra = "") {
  const sizeClass = size === "lg" ? "h-[72px] text-[17px]" : "h-[60px] text-[14px]";
  const lookClass =
    look === "solid"
      ? "bg-primary text-primary-ink primary-glow disabled:opacity-45 disabled:shadow-none"
      : "border-2 border-ink text-ink";
  return `flex w-full items-center justify-center rounded-full font-display tracking-[0.12em] uppercase transition active:scale-[0.99] ${sizeClass} ${lookClass} ${extra}`;
}

export function PillButton({
  look = "solid",
  size = "lg",
  className = "",
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { look?: ButtonLook; size?: ButtonSize }) {
  return <button type="button" {...props} className={pillClass(look, size, className)} />;
}

export function PillLink({
  to,
  look = "solid",
  size = "lg",
  children,
}: {
  to: string;
  look?: ButtonLook;
  size?: ButtonSize;
  children: ReactNode;
}) {
  return (
    <Link to={to} className={pillClass(look, size)}>
      {children}
    </Link>
  );
}

/** The main action, pinned to the bottom of the screen where the thumb is. */
export function BottomBar({ children }: { children: ReactNode }) {
  return (
    <div className="sticky bottom-0 z-10 bg-ground px-6 pt-3 pb-[max(env(safe-area-inset-bottom),20px)] transition-colors duration-200">
      {children}
    </div>
  );
}

export function TextAction({ className = "", ...props }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" {...props} className={`action h-11 text-[15px] disabled:opacity-50 ${className}`} />;
}

export function Note({ tone = "muted", children }: { tone?: "muted" | "danger"; children: ReactNode }) {
  if (tone === "danger") {
    return (
      <p role="alert" className="text-[15px] leading-[22px] font-medium text-danger">
        {children}
      </p>
    );
  }
  return <p className="text-[14px] leading-5 text-muted">{children}</p>;
}

export function Field({
  label,
  hint,
  className = "",
  ...props
}: InputHTMLAttributes<HTMLInputElement> & { label: string; hint?: string }) {
  const id = useId();
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-baseline justify-between">
        <label htmlFor={id} className="text-[17px] font-semibold">
          {label}
        </label>
        {hint ? <span className="text-[14px] text-muted">{hint}</span> : null}
      </div>
      <input
        id={id}
        {...props}
        className={`h-14 w-full rounded-[10px] border border-field-line bg-field px-4 text-[17px] text-ink placeholder:text-muted focus:border-action focus:outline-2 focus:outline-offset-0 focus:outline-action ${className}`}
      />
    </div>
  );
}

/** Radio option drawn as a full-width row. */
export function Choice({
  name,
  checked,
  onChange,
  label,
  detail,
}: {
  name: string;
  checked: boolean;
  onChange: () => void;
  label: string;
  detail?: string;
}) {
  return (
    <label
      className={`flex h-[60px] cursor-pointer items-center gap-3.5 rounded-[10px] px-4 ${
        checked ? "border-2 border-action bg-field" : "border border-field-line px-[17px]"
      }`}
    >
      <input
        type="radio"
        name={name}
        checked={checked}
        onChange={onChange}
        className="size-[22px] accent-(--action)"
      />
      <span className="grow text-[17px] font-medium">{label}</span>
      {detail ? <span className="text-[15px] text-muted">{detail}</span> : null}
    </label>
  );
}

/** Bottom sheet. Always drawn in the base theme, even over the pink "open" screen. */
export function Sheet({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const titleId = useId();
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    document.addEventListener("keydown", onKey);
    const { overflow } = document.body.style;
    document.body.style.overflow = "hidden";
    return () => {
      document.removeEventListener("keydown", onKey);
      document.body.style.overflow = overflow;
    };
  }, [onClose]);

  return (
    <div className="fixed inset-0 z-50 flex items-end justify-center bg-black/55 sm:items-center sm:p-4" onClick={onClose}>
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onClick={(e) => e.stopPropagation()}
        className="theme-base max-h-[92dvh] w-full max-w-md overflow-y-auto rounded-t-[20px] bg-sheet px-6 pt-4 pb-[max(env(safe-area-inset-bottom),24px)] font-body sm:rounded-[20px]"
      >
        <div className="flex items-center justify-between">
          <h2 id={titleId} className="font-display text-[20px] leading-7 tracking-[-0.01em]">
            {title}
          </h2>
          <button type="button" aria-label="Close" onClick={onClose} className="-mr-2 flex size-11 items-center justify-center text-muted">
            <X aria-hidden="true" className="size-[22px]" />
          </button>
        </div>
        <div className="mt-4 flex flex-col gap-5">{children}</div>
      </div>
    </div>
  );
}
