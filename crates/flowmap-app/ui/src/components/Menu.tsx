import { useEffect, useId, useRef, useState } from "react";

/**
 * A menu button (WAI-ARIA menu button pattern): a choice is made only by Enter, Space or a
 * click, never by moving through the items, which a `<select>` would turn into one action per
 * arrow key on Windows and Linux. Down or Up on the button opens it at the first or last item;
 * in the menu the arrows wrap, Home and End go to the ends, Escape closes it and gives the focus
 * back, and Tab or a click elsewhere closes it.
 */
export function Menu<T extends string>({
  label,
  name,
  menuLabel,
  items,
  disabled = false,
  className,
  onPick,
}: {
  /** What the button shows. */
  label: React.ReactNode;
  /** The button's name, when what it shows is not words. */
  name?: string;
  menuLabel: string;
  items: readonly (readonly [T, string])[];
  disabled?: boolean;
  /** A class for the menu button's wrapper, beside `menu-button`. */
  className?: string;
  onPick: (item: T) => void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const button = useRef<HTMLButtonElement>(null);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const root = useRef<HTMLDivElement>(null);
  const menuId = useId();

  useEffect(() => {
    if (open) refs.current[active]?.focus();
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
  const pick = (item: T): void => {
    close();
    onPick(item);
  };
  const openAt = (i: number): void => {
    setActive(i);
    setOpen(true);
  };
  const last = items.length - 1;

  return (
    <div className={className ? `menu-button ${className}` : "menu-button"} ref={root}>
      <button
        ref={button}
        className="act ghost"
        aria-label={name}
        title={name}
        disabled={disabled}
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
        {label}
      </button>
      {open && (
        <div
          id={menuId}
          role="menu"
          aria-label={menuLabel}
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
          {items.map(([item, text], i) => (
            <button
              key={item}
              ref={(el) => {
                refs.current[i] = el;
              }}
              role="menuitem"
              tabIndex={i === active ? 0 : -1}
              onClick={() => {
                pick(item);
              }}
            >
              {text}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
