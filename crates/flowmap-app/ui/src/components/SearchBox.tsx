import { useEffect, useId, useRef, useState } from "react";
import { isSearchKey } from "../model/keys";
import type { BoxKind, Hit } from "../types";

/** The short kind a search hit shows. */
const HIT_KIND: Readonly<Record<BoxKind, string>> = {
  system: "box",
  function: "fn",
  file: "file",
  folder: "folder",
  store: "store",
  actor: "actor",
  usecase: "case",
  group: "group",
};

/** The search shortcut as this platform writes it. */
const SHORTCUT = /mac|iphone|ipad/i.test(navigator.userAgent) ? "⌘K" : "Ctrl+K";

/** How a search over the toolbar ended: dismissed (Escape or a jump), or left empty for another control. */
export type SearchEnd = "dismissed" | "left";

/**
 * Finds a box or a datum by name and jumps to it (design: Search). `/` or ⌘K focuses it. In a narrow
 * window it opens over the toolbar (`autoFocus`) and says how it ended (`onDone`).
 */
export function SearchBox({
  find,
  kindOf,
  onJump,
  autoFocus = false,
  onDone,
}: {
  find: (q: string) => Promise<Hit[]>;
  kindOf: (box: string) => BoxKind;
  onJump: (h: Hit) => void;
  autoFocus?: boolean;
  onDone?: (how: SearchEnd) => void;
}): React.JSX.Element {
  const [q, setQ] = useState("");
  const [hits, setHits] = useState<Hit[] | null>(null);
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const asked = useRef(0);
  // The pause after leaving the field, before the hits close; cancelled by coming back or unmounting.
  const leaving = useRef<number | undefined>(undefined);
  useEffect(
    () => (): void => {
      window.clearTimeout(leaving.current);
    },
    [],
  );
  const listId = useId();
  // The latest `find`, so a new view does not ask again for what is typed.
  const findRef = useRef(find);
  findRef.current = find;
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (isSearchKey(e)) {
        e.preventDefault();
        input.current?.focus();
        input.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return (): void => {
      window.removeEventListener("keydown", onKey);
    };
  }, []);
  useEffect(() => {
    if (autoFocus) input.current?.focus();
  }, [autoFocus]);
  useEffect(() => {
    if (!q.trim()) {
      setHits(null);
      return;
    }
    // The newest question wins: an older answer arriving late is dropped.
    const n = ++asked.current;
    const t = window.setTimeout(() => {
      findRef.current(q).then(
        (h) => {
          if (n !== asked.current) return;
          setHits(h);
          setActive(0);
        },
        () => {
          if (n === asked.current) setHits([]);
        },
      );
    }, 120);
    return (): void => {
      window.clearTimeout(t);
    };
  }, [q]);
  const jump = (h: Hit | undefined): void => {
    if (!h) return;
    // An answer still on its way is for the question just answered.
    asked.current++;
    onJump(h);
    setHits(null);
    input.current?.blur();
    onDone?.("dismissed");
  };
  return (
    <div className="search">
      <input
        ref={input}
        type="search"
        value={q}
        placeholder={`Find a function or datum  ${SHORTCUT}`}
        aria-label="Find a function or datum"
        aria-expanded={hits !== null}
        aria-controls={listId}
        aria-activedescendant={hits?.length ? `${listId}-${active}` : undefined}
        aria-autocomplete="list"
        role="combobox"
        spellCheck={false}
        onChange={(e) => {
          setQ(e.target.value);
        }}
        onFocus={() => {
          window.clearTimeout(leaving.current);
          if (!q.trim()) return;
          const n = ++asked.current;
          find(q).then(
            (h) => {
              if (n === asked.current) setHits(h);
            },
            () => {},
          );
        }}
        onBlur={() => {
          window.clearTimeout(leaving.current);
          leaving.current = window.setTimeout(() => {
            setHits(null);
            if (!input.current?.value.trim()) onDone?.("left");
          }, 150);
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown") {
            e.preventDefault();
            setActive((a) => Math.min(a + 1, (hits?.length ?? 1) - 1));
          } else if (e.key === "ArrowUp") {
            e.preventDefault();
            setActive((a) => Math.max(a - 1, 0));
          } else if (e.key === "Enter") {
            e.preventDefault();
            jump(hits?.[active]);
          } else if (e.key === "Escape") {
            setQ("");
            setHits(null);
            input.current?.blur();
            onDone?.("dismissed");
          }
        }}
      />
      {hits !== null && (
        <ul className="hits" id={listId} role="listbox" aria-label="Search results">
          {hits.length === 0 ? (
            <li className="none">Nothing in this use case is called that</li>
          ) : (
            hits.map((h, i) => (
              <li
                key={`${h.kind}:${h.box}:${h.label}`}
                id={`${listId}-${i}`}
                role="option"
                aria-selected={i === active}
                onMouseEnter={() => {
                  setActive(i);
                }}
                onMouseDown={(e) => {
                  e.preventDefault();
                  jump(h);
                }}
              >
                <span className={`hk ${h.kind === "datum" ? "hk-datum" : ""}`}>
                  {h.kind === "datum" ? "data" : HIT_KIND[kindOf(h.box)]}
                </span>
                <span className="hl">{h.label}</span>
                {h.detail && <small>{h.detail}</small>}
              </li>
            ))
          )}
        </ul>
      )}
    </div>
  );
}
