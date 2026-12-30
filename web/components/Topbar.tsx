"use client";

import { useEffect, useId, useRef, useState, useSyncExternalStore } from "react";
import Link from "next/link";
import { GearIcon, MenuIcon, MoonIcon, SunIcon } from "@/components/icons";
import { useShell } from "@/components/shell-context";
import { setPref, useMedia, usePref, useResolvedPalette, useResolvedTheme } from "@/lib/prefs";

export const VERSION = process.env.NEXT_PUBLIC_APP_VERSION ?? "";

const noop = () => () => {};

/** The host this instance is served from — client-only, so prerendered pages hydrate cleanly. */
export function useHost() {
  return useSyncExternalStore(noop, () => window.location.host, () => "");
}

function themeLabel(theme: "light" | "dark", palette: "paper" | "github") {
  const appearance = theme === "dark" ? "Dark" : "Light";
  return palette === "github" ? `GitHub · ${appearance}` : appearance;
}

export function ThemeToggle() {
  const themePref = usePref("theme");
  const palette = useResolvedPalette();
  const theme = useResolvedTheme();
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const menuId = useId();
  const label = themeLabel(theme, palette);

  useEffect(() => {
    if (!open) return;
    const onPointer = (e: PointerEvent) => {
      if (wrap.current && !wrap.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  return (
    <div className="theme-menu" ref={wrap}>
      <button
        type="button"
        className="btn btn--quiet"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={menuId}
        aria-label={`Theme: ${label}`}
        title={label}
        onClick={() => setOpen((v) => !v)}
      >
        {theme === "dark" ? <MoonIcon /> : <SunIcon />}
        <span className="btn__label">{label}</span>
      </button>
      {open && (
        <div className="menu" id={menuId} role="menu" aria-label="Theme">
          <p className="menu__label">Appearance</p>
          {(
            [
              ["light", "Light"],
              ["dark", "Dark"],
              ["system", "System"],
            ] as const
          ).map(([value, text]) => (
            <button
              key={value}
              type="button"
              role="menuitemradio"
              aria-checked={themePref === value}
              aria-pressed={themePref === value}
              onClick={() => {
                setPref("theme", value);
                setOpen(false);
              }}
            >
              {text}
              {themePref === value ? (
                <svg className="menu__check" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" aria-hidden="true">
                  <path d="M5 12.5 10 17.5 19 7" />
                </svg>
              ) : null}
            </button>
          ))}
          <p className="menu__label">Palette</p>
          {(
            [
              ["paper", "Paper"],
              ["github", "GitHub"],
            ] as const
          ).map(([value, text]) => (
            <button
              key={value}
              type="button"
              role="menuitemradio"
              aria-checked={palette === value}
              aria-pressed={palette === value}
              onClick={() => {
                setPref("palette", value);
                setOpen(false);
              }}
            >
              {text}
              {palette === value ? (
                <svg className="menu__check" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" aria-hidden="true">
                  <path d="M5 12.5 10 17.5 19 7" />
                </svg>
              ) : null}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

type TopbarProps = {
  title?: string;
  /** muted text in place of a title (home shows the host) */
  meta?: string;
  actions?: React.ReactNode;
  settingsLink?: boolean;
};

export default function Topbar({ title, meta, actions, settingsLink = true }: TopbarProps) {
  const { drawer, toggleSidebar } = useShell();
  const sidebar = usePref("sidebar");
  const narrow = useMedia("(max-width: 760px)");
  const expanded = narrow ? drawer : sidebar !== "collapsed";

  return (
    <header className="topbar">
      <button
        className="btn btn--quiet btn--icon"
        onClick={toggleSidebar}
        aria-expanded={expanded}
        aria-label={expanded ? "Hide threads" : "Show threads"}
        title={`${expanded ? "Hide" : "Show"} threads  [`}
      >
        <MenuIcon />
      </button>
      {title ? <span className="topbar__title">{title}</span> : meta ? <span className="meta topbar__host">{meta}</span> : null}
      <span className="topbar__spacer" />
      {actions}
      <ThemeToggle />
      {settingsLink && (
        <Link className="btn btn--quiet" href="/settings/" aria-label="Settings">
          <GearIcon size={14} className="topbar__icon-narrow" />
          <span className="btn__label">Settings</span>
        </Link>
      )}
    </header>
  );
}
