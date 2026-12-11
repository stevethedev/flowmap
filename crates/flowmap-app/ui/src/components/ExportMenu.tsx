import { useEffect, useId, useRef, useState } from "react";

export type ExportFormat = "mermaid" | "svg" | "json";

const FORMATS: readonly (readonly [ExportFormat, string])[] = [
  ["mermaid", "Mermaid (Markdown)"],
  ["svg", "SVG image"],
  ["json", "JSON"],
];

/**
 * Export as a menu button (WAI-ARIA menu button pattern): a choice is made only by Enter, Space
 * or a click, never by moving through the formats, which a `<select>` turns into one save dialog
 * per arrow key on Windows and Linux.
 */
export function ExportMenu({ onExport }: { onExport: (format: ExportFormat) => void }): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const button = useRef<HTMLButtonElement>(null);
  const items = useRef<(HTMLButtonElement | null)[]>([]);
  const root = useRef<HTMLDivElement>(null);
  const menuId = useId();

  useEffect(() => {
    if (open) items.current[active]?.focus();
  }, [open, active]);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent): void => {
      if (e.target instanceof Node && !root.current?.contains(e.target)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return (): void => {
      document.removeEventListener("pointerdown", away);
    };
  }, [open]);

  const close = (): void => {
    setOpen(false);
    button.current?.focus();
  };
  const pick = (format: ExportFormat): void => {
    close();
    onExport(format);
  };
  const openAt = (i: number): void => {
    setActive(i);
    setOpen(true);
  };
  const last = FORMATS.length - 1;

  return (
    <div className="menu-button" ref={root}>
      <button
        ref={button}
        className="act ghost"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        onClick={() => {
          if (open) close();
          else openAt(0);
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            openAt(e.key === "ArrowDown" ? 0 : last);
          }
        }}
      >
        Export
      </button>
      {open && (
        <div
          id={menuId}
          role="menu"
          aria-label="Export as"
          className="menu"
          onKeyDown={(e) => {
            const moves: Partial<Record<string, number>> = {
              ArrowDown: active === last ? 0 : active + 1,
              ArrowUp: active === 0 ? last : active - 1,
              Home: 0,
              End: last,
            };
            const to = moves[e.key];
            if (to !== undefined) {
              e.preventDefault();
              setActive(to);
            } else if (e.key === "Escape") {
              e.preventDefault();
              close();
            } else if (e.key === "Tab") {
              setOpen(false);
            }
          }}
        >
          {FORMATS.map(([format, label], i) => (
            <button
              key={format}
              ref={(el) => {
                items.current[i] = el;
              }}
              role="menuitem"
              tabIndex={i === active ? 0 : -1}
              onClick={() => {
                pick(format);
              }}
            >
              {label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
