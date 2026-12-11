import {
  BaseEdge,
  EdgeLabelRenderer,
  Handle,
  MarkerType,
  Position,
  ReactFlow,
  ReactFlowProvider,
  getBezierPath,
  useEdgesState,
  useNodesState,
  useReactFlow,
  type Edge,
  type EdgeProps,
  type Node,
  type NodeProps,
} from "@xyflow/react";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { backend } from "./backend";
import {
  EMPTY,
  absolute,
  changes,
  edgeLabel,
  fmtSet,
  layout,
  placeLabels,
  shownNotes,
  whenLabel,
  type Changes,
  type Placed,
} from "./layout";
import { boxFacts, countsFunctions, crumbs, groupBy, kindOfId, type BoxFacts } from "./model/boxes";
import { focusRect, shotOf } from "./model/camera";
import { outlineKey, outlineRows, type Row } from "./model/outline";
import { asCamera, asSelection, parseJson, type Camera } from "./model/saved";
import { searchBoxes } from "./model/search";
import { markOf, strongest, type Mark, type Selection, type Trace } from "./model/selection";
import { SINCE_BADGE, sinceOf, sinceSentence, xkey, type Since } from "./model/since";
import type {
  Analyzed,
  BoxKind,
  CodeTarget,
  Commit,
  Diagnostics,
  Exchange,
  Hit,
  Note,
  Opened,
  SuggestedUseCase,
  Updated,
  View,
  VisibleBox,
} from "./types";

interface Ui extends BoxFacts {
  trace: Trace | null;
  mark: (datum: string) => Mark;
  pickDatum: (d: string) => void;
  toggle: (id: string, opening: boolean) => void;
  /** Where a numbered datum was made (Rule 2.7). */
  madeAt: (datum: string) => string | null;
  /** What the last save changed, for a few seconds. */
  changed: Changes | null;
  /** Names the traced datum on every line; "" gives back the code's name. An error, or null. */
  rename: (datum: string, name: string) => Promise<string | null>;
  /** The selected box, which a search can choose as well as a click. */
  selectedBox: string | null;
  /** Against an earlier commit: how a box or an exchange differs, if it does. */
  since: Since | null;
  /** The boxes open now, for finding a line's calls in the code. */
  open: string[];
}

/** The use-case picker's entry for the system view (design: System view). */
const SYSTEM_CASE = "__system__";

const UiContext = createContext<Ui | null>(null);
const useUi = (): Ui => {
  const ui = useContext(UiContext);
  if (!ui) throw new Error("useUi outside UiContext.Provider");
  return ui;
};

/** A set, each datum clickable; long sets show their first items and a count. */
function DataSet({ items, max = 3 }: { items: string[]; max?: number }): React.JSX.Element {
  const ui = useUi();
  const [all, setAll] = useState(false);
  if (items.length === 0) return <span className="set">{EMPTY}</span>;
  const shown = all ? items : items.slice(0, max);
  const more = items.length - shown.length;
  return (
    <span className="set">
      {"{"}
      {shown.map((d, i) => (
        <span key={d}>
          {i > 0 && ", "}
          <button
            className={`datum m-${ui.mark(d)}`}
            onClick={(e) => {
              e.stopPropagation();
              ui.pickDatum(d);
            }}
            title={`Trace ${d}`}
          >
            {d}
          </button>
        </span>
      ))}
      {more > 0 && (
        <button
          className="more"
          onClick={(e) => {
            e.stopPropagation();
            setAll(true);
          }}
        >
          , +{more}
        </button>
      )}
      {"}"}
    </span>
  );
}

function NoteLine({ n, max = 3 }: { n: Note; max?: number }): React.JSX.Element {
  return (
    <div className={`note v-${n.verb}`}>
      <b>{n.verb}</b> <DataSet items={n.data} max={max} />
      {n.from.length > 0 && (
        <>
          {" "}
          from <DataSet items={n.from} max={max} />
        </>
      )}
    </div>
  );
}

type BoxData = { box: VisibleBox };
type BoxNode = Node<BoxData, "box">;

function BoxView({ data, selected }: NodeProps<BoxNode>): React.JSX.Element {
  const ui = useUi();
  const b = data.box;
  const notes = ui.notesOf.get(b.id) ?? [];
  const gaps = ui.gapsOf.get(b.id) ?? [];
  const { shown, more } = shownNotes(notes);
  const faded = ui.trace && notes.every((n) => [...n.data, ...n.from].every((d) => ui.mark(d) === "faded"));
  const since = ui.since?.boxes.get(b.id);
  const cls = [
    "box",
    `k-${b.kind}`,
    b.open ? "is-open" : "is-closed",
    selected || ui.selectedBox === b.id ? "is-selected" : "",
    gaps.length > 0 ? "has-gap" : "",
    faded && !b.open ? "is-faded" : "",
    ui.changed?.boxes.has(b.id) ? "is-changed" : "",
    since ? `since-${since}` : "",
  ].join(" ");
  return (
    <div
      className={cls}
      onDoubleClick={(e) => {
        e.stopPropagation();
        if (b.children > 0) ui.toggle(b.id, !b.open);
      }}
    >
      <Handle type="target" position={Position.Left} />
      <Handle type="source" position={Position.Right} />
      <div className="box-head">
        <span className="box-label">{b.label}</span>
        {since && <span className="since-badge">{SINCE_BADGE[since]}</span>}
        {b.children > 0 && (
          <button
            className="box-toggle nodrag"
            onClick={(e) => {
              e.stopPropagation();
              ui.toggle(b.id, !b.open);
            }}
            aria-label={b.open ? `Close ${b.label}` : `Open ${b.label}`}
          >
            {b.open ? "Close" : "Open"}
          </button>
        )}
      </div>
      {b.kind === "usecase" && <div className="box-sub">use case · open to see its diagram</div>}
      {!b.open && countsFunctions(b.kind) && (
        <div className="box-sub">
          {b.functions} {b.functions === 1 ? "function" : "functions"}
        </div>
      )}
      {!b.open && shown.map((n, i) => <NoteLine key={i} n={n} />)}
      {!b.open && more > 0 && <div className="box-sub">+{more} more</div>}
      {!b.open &&
        gaps.slice(0, 2).map((g, i) => (
          <div key={i} className="gap-line">
            gap: {g}
          </div>
        ))}
    </div>
  );
}

type XData = { x: Exchange; onPick: (id: number) => void; at?: { x: number; y: number } };
type XEdge = Edge<XData, "exchange">;

function ExchangeEdge(props: EdgeProps<XEdge>): React.JSX.Element | null {
  const ui = useUi();
  if (!props.data) return null;
  const { x, onPick, at } = props.data;
  const [path, mx, my] = getBezierPath(props);
  // Placed apart from the other labels; a short dashed tie when it moved off its line.
  const lx = at?.x ?? mx;
  const ly = at?.y ?? my;
  const tied = Math.abs(ly - my) > 18;
  const mark = strongest(
    [...x.given, ...x.got].map((d) => ui.mark(d)),
    ui.trace !== null,
  );
  const [a, b] = edgeLabel(x.given, x.got);
  const when = whenLabel(x.when);
  const cond = x.when ? "is-cond" : "";
  const fresh = ui.changed?.exchanges.has(x.id) ? "is-changed" : "";
  const compared = ui.since;
  const was = compared?.exchanges.get(xkey(x.asker, x.answerer, x.given, x.got));
  const since = was ? `since-${was.change}` : "";
  return (
    <>
      <BaseEdge
        path={path}
        markerEnd={props.markerEnd}
        className={`xedge m-${mark} ${cond} ${fresh} ${since} ${props.selected ? "is-selected" : ""}`}
      />
      {tied && <path d={`M${mx},${my} L${lx},${ly}`} className={`xtie m-${mark}`} />}
      <EdgeLabelRenderer>
        <button
          className={`xlabel nodrag nopan m-${mark} ${fresh} ${since} ${props.selected ? "is-selected" : ""}`}
          style={{ transform: `translate(-50%, -50%) translate(${lx}px, ${ly}px)` }}
          onClick={() => {
            onPick(x.id);
          }}
          title={`${a} ${b}${x.when ? ` when ${x.when}` : ""}${
            compared && was?.was ? `\nat ${compared.commit.short}: ${edgeLabel(was.was.given, was.was.got).join(" ")}` : ""
          }`}
        >
          {was && <span className="since-badge">{SINCE_BADGE[was.change]}</span>}
          <span>{a}</span>
          <span>{b}</span>
          {was?.was && (
            <span className="since-was">
              was {fmtSet(was.was.given)} {fmtSet(was.was.got)}
            </span>
          )}
          {when && <span className="when">{when}</span>}
        </button>
      </EdgeLabelRenderer>
    </>
  );
}

const nodeTypes = { box: BoxView };
const edgeTypes = { exchange: ExchangeEdge };

/**
 * The same diagram for the keyboard and screen readers: a WAI-ARIA tree. Up and Down move,
 * Right opens a box or goes into it, Left closes it or goes to its parent, Enter selects,
 * Home and End go to the ends.
 */
function Outline({
  view,
  sel,
  boxOf,
  onSelect,
  onToggle,
}: {
  view: View;
  sel: Selection;
  boxOf: Map<string, VisibleBox>;
  onSelect: (s: Selection) => void;
  onToggle: (id: string, opening: boolean) => void;
}): React.JSX.Element {
  const rows = useMemo(() => outlineRows(view), [view]);
  const [focus, setFocus] = useState<string>(rows[0]?.key ?? "");
  const refs = useRef(new Map<string, HTMLLIElement>());
  const current = rows.findIndex((r) => r.key === focus);
  const at = current >= 0 ? current : 0;
  useEffect(() => {
    if (current < 0 && rows.length > 0) setFocus(rows[0].key);
  }, [current, rows]);
  const move = (i: number): void => {
    const r = rows.at(i);
    if (!r) return;
    setFocus(r.key);
    refs.current.get(r.key)?.focus();
  };
  const label = (id: string): string => boxOf.get(id)?.label ?? id;
  const select = (r: Row): void => {
    onSelect(r.kind === "box" ? { kind: "box", id: r.box.id } : { kind: "exchange", id: r.x.id });
  };
  const onKey = (e: React.KeyboardEvent): void => {
    const step = outlineKey(rows, at, e.key);
    if (!step) return;
    if ("to" in step) move(step.to);
    else if ("toggle" in step) onToggle(step.toggle, step.opening);
    else select(step.select);
    e.preventDefault();
  };

  return (
    <div className="outline">
      <ul role="tree" aria-label="Diagram outline" onKeyDown={onKey}>
        {rows.map((r, i) => {
          const selected =
            (r.kind === "box" && sel?.kind === "box" && sel.id === r.box.id) ||
            (r.kind === "exchange" && sel?.kind === "exchange" && sel.id === r.x.id);
          const expandable = r.kind === "box" && r.box.children > 0;
          return (
            <li
              key={r.key}
              ref={(el) => {
                if (el) refs.current.set(r.key, el);
                else refs.current.delete(r.key);
              }}
              role="treeitem"
              aria-level={r.level}
              aria-expanded={expandable ? r.box.open : undefined}
              aria-selected={selected}
              tabIndex={i === at ? 0 : -1}
              className={`o-${r.kind}${selected ? " sel" : ""}`}
              style={{ paddingLeft: 12 + (r.level - 1) * 18 }}
              onFocus={() => {
                setFocus(r.key);
              }}
              onClick={() => {
                setFocus(r.key);
                select(r);
              }}
            >
              {r.kind === "box" ? (
                <>
                  <span className="twist" aria-hidden="true">
                    {expandable ? (r.box.open ? "▾" : "▸") : "·"}
                  </span>
                  <b>{r.box.label}</b> <span className="kind">{r.box.kind}</span>
                  {r.box.functions > 0 && <span className="kind"> · {r.box.functions} functions</span>}
                </>
              ) : (
                <>
                  Exchange {fmtSet(r.x.given)} For {fmtSet(r.x.got)} with <b>{label(r.x.answerer)}</b>
                  {r.x.when && <span className="kind"> when {r.x.when}</span>}
                </>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

/** The short kind a search hit shows. */
const HIT_KIND: Readonly<Record<BoxKind, string>> = {
  system: "box",
  function: "fn",
  file: "file",
  folder: "folder",
  store: "store",
  actor: "actor",
  usecase: "case",
};

/** Finds a box or a datum by name and jumps to it (design: Search). `/` or ⌘F focuses it. */
function SearchBox({
  find,
  kindOf,
  onJump,
}: {
  find: (q: string) => Promise<Hit[]>;
  kindOf: (box: string) => BoxKind;
  onJump: (h: Hit) => void;
}): React.JSX.Element {
  const [q, setQ] = useState("");
  const [hits, setHits] = useState<Hit[] | null>(null);
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const asked = useRef(0);
  // The latest `find`, so a new view does not ask again for what is typed.
  const findRef = useRef(find);
  findRef.current = find;
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
      if (((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") || (e.key === "/" && !typing)) {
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
  };
  return (
    <div className="search">
      <input
        ref={input}
        type="search"
        value={q}
        placeholder="Find a function or datum  /"
        aria-label="Find a function or datum"
        aria-expanded={hits !== null}
        aria-controls="search-hits"
        aria-activedescendant={hits?.length ? `hit-${active}` : undefined}
        role="combobox"
        spellCheck={false}
        onChange={(e) => {
          setQ(e.target.value);
        }}
        onFocus={() => {
          if (!q.trim()) return;
          const n = ++asked.current;
          find(q).then(
            (h) => {
              if (n === asked.current) setHits(h);
            },
            () => {},
          );
        }}
        onBlur={() =>
          window.setTimeout(() => {
            setHits(null);
          }, 150)
        }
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
          }
        }}
      />
      {hits !== null && (
        <ul className="hits" id="search-hits" role="listbox">
          {hits.length === 0 ? (
            <li className="none">Nothing in this use case is called that</li>
          ) : (
            hits.map((h, i) => (
              <li
                key={`${h.kind}:${h.box}:${h.label}`}
                id={`hit-${i}`}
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

/** Use cases the code seems to have, to add to .flowmap/use-cases.toml (spec: Rule 6.13). */
function SuggestionsPanel({
  found,
  onAdd,
  onClose,
}: {
  found: SuggestedUseCase[] | null;
  onAdd: (id: string) => Promise<string | null>;
  onClose: () => void;
}): React.JSX.Element {
  const [filter, setFilter] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState<string | null>(null);
  const shown = (found ?? []).filter((s) => `${s.title} ${s.entry} ${s.actor}`.toLowerCase().includes(filter.trim().toLowerCase()));
  const groups: [string, SuggestedUseCase[]][] = [
    ["Routes", shown.filter((s) => s.actor === "Client")],
    ["Queue stages", shown.filter((s) => s.actor === "Queue")],
  ];
  return (
    <aside className="suggest" aria-label="Find use cases">
      <h2>Find use cases</h2>
      <p className="kind">
        Read from the code; nothing runs. Adding one writes it to <code>.flowmap/use-cases.toml</code> and opens it.
      </p>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
      </p>
      {found === null ? (
        <p className="kind" role="status">
          Reading the code…
        </p>
      ) : found.length === 0 ? (
        <p className="kind">No routes or queue stages found. A use case can still be added by hand.</p>
      ) : (
        <>
          <label className="filter" htmlFor="suggest-filter">
            Filter
          </label>
          <input
            id="suggest-filter"
            className="filter"
            value={filter}
            spellCheck={false}
            onChange={(e) => {
              setFilter(e.target.value);
            }}
          />
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          {groups
            .filter(([, xs]) => xs.length > 0)
            .map(([name, xs]) => (
              <section key={name}>
                <h3>
                  {name} <small>{xs.length}</small>
                </h3>
                <ul className="suggestions">
                  {xs.map((s) => (
                    <li key={s.id}>
                      <div className="what">
                        <strong>{s.title}</strong>
                        <small>{s.at}</small>
                      </div>
                      <button
                        className="act small"
                        disabled={adding !== null}
                        aria-label={`Add ${s.title}`}
                        onClick={() => {
                          setAdding(s.id);
                          void onAdd(s.id)
                            .then(setError, (e: unknown) => {
                              setError(String(e));
                            })
                            .finally(() => {
                              setAdding(null);
                            });
                        }}
                      >
                        {adding === s.id ? "Adding…" : "Add"}
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            ))}
        </>
      )}
    </aside>
  );
}

/** What the run says about itself (design: Edge cases, "Trust"). */
function DiagnosticsPanel({
  diag,
  view,
  stale,
  onClose,
}: {
  diag: Diagnostics;
  view: View | null;
  stale: string | null;
  onClose: () => void;
}): React.JSX.Element {
  const total = diag.stages.reduce((n, s) => n + s.millis, 0);
  const rate = diag.imports > 0 ? Math.round((diag.resolved / diag.imports) * 100) : 100;
  return (
    <aside className="diag" aria-label="Diagnostics">
      <h2>Diagnostics</h2>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
      </p>
      {stale && <p className="stale-note">{stale}</p>}
      <h3>Files</h3>
      <p>
        {diag.files.toLocaleString()} source files read in {total} ms
      </p>
      <table className="stages">
        <tbody>
          {diag.stages.map((s) => (
            <tr key={s.name}>
              <td>{s.name}</td>
              <td className="num">{s.millis} ms</td>
            </tr>
          ))}
        </tbody>
      </table>
      <h3>Syntax errors</h3>
      {diag.broken.length === 0 ? (
        <p className="ev">None</p>
      ) : (
        <ul>
          {diag.broken.map((b) => (
            <li key={b.file}>
              <code>
                {b.file}:{b.line}
              </code>{" "}
              {b.message}
            </li>
          ))}
        </ul>
      )}
      <h3>Imports</h3>
      <p>
        {diag.resolved} of {diag.imports} workspace imports resolve ({rate}%); {diag.packages} outside packages.
      </p>
      {diag.unresolved.length > 0 && (
        <ul>
          {diag.unresolved.map((u) => (
            <li key={`${u.file} ${u.specifier}`}>
              <code>{u.specifier}</code> in <code>{u.file}</code>
            </li>
          ))}
        </ul>
      )}
      <h3>Gaps</h3>
      {!view || view.gaps.length === 0 ? (
        <p className="ev">None</p>
      ) : (
        <ul>
          {view.gaps.map((g) => (
            <li key={`${g.box} ${g.text}`}>
              <code>{g.text}</code>
            </li>
          ))}
        </ul>
      )}
    </aside>
  );
}

/** Gives the traced datum a name that holds on every line, saved in .flowmap/names.toml. */
function RenameDatum({ datum }: { datum: string }): React.JSX.Element {
  const ui = useUi();
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(datum.replace(/#\d+$/, ""));
  const [error, setError] = useState<string | null>(null);
  const save = async (n: string): Promise<void> => {
    const e = await ui.rename(datum, n);
    setError(e);
    if (!e) setEditing(false);
  };
  if (!editing) {
    return (
      <p>
        <button
          className="act ghost"
          onClick={() => {
            setEditing(true);
          }}
        >
          Rename
        </button>
      </p>
    );
  }
  return (
    <form
      className="rename"
      onSubmit={(e) => {
        e.preventDefault();
        void save(name);
      }}
    >
      <label htmlFor="rename-datum">Name on every line</label>
      <input
        id="rename-datum"
        value={name}
        autoFocus
        spellCheck={false}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? "rename-error" : undefined}
        onChange={(e) => {
          setName(e.target.value);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            setEditing(false);
          }
        }}
      />
      <div className="row">
        <button className="act" type="submit">
          Save
        </button>
        <button className="act ghost" type="button" onClick={() => void save("")}>
          Use the code's name
        </button>
        <button
          className="act ghost"
          type="button"
          onClick={() => {
            setEditing(false);
          }}
        >
          Cancel
        </button>
      </div>
      {error && (
        <p id="rename-error" className="error" role="alert">
          {error}
        </p>
      )}
    </form>
  );
}

/** Where a box or a line is in the code, each place a button that opens it in the editor. */
function CodePlaces({ target }: { target: CodeTarget }): React.JSX.Element | null {
  const ui = useUi();
  const [places, setPlaces] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editors, setEditors] = useState<{ chosen: string; known: [string, string][] } | null>(null);
  const key = JSON.stringify(target);
  useEffect(() => {
    let live = true;
    setPlaces(null);
    setError(null);
    backend.codePlaces(target, ui.open).then(
      (p) => {
        if (live) setPlaces(p);
      },
      () => {
        if (live) setPlaces([]);
      },
    );
    return (): void => {
      live = false;
    };
    // `key` stands for `target`, which is a new object on every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, ui.open]);
  useEffect(() => {
    backend.editors().then(setEditors, () => {});
  }, []);
  if (!places || places.length === 0) return null;
  const shown = places.slice(0, 12);
  return (
    <section className="code">
      <h3>In the code</h3>
      <div className="code-places">
        {shown.map((p, i) => (
          <button
            key={p}
            className="link"
            title={`Open ${p}`}
            onClick={() => {
              setError(null);
              backend.openCode(target, ui.open, i).catch((e: unknown) => {
                setError(String(e));
              });
            }}
          >
            {p}
          </button>
        ))}
        {places.length > shown.length && <small>+{places.length - shown.length} more</small>}
      </div>
      {editors && (
        <label className="editor-pick">
          Opens in{" "}
          <select
            value={editors.chosen}
            onChange={(e) => {
              const chosen = e.target.value;
              backend.setEditor(chosen).then(
                () => {
                  setEditors({ ...editors, chosen });
                },
                (err: unknown) => {
                  setError(String(err));
                },
              );
            }}
          >
            {editors.known.map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </label>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}

/** Since an earlier commit: how many lines changed, and what is gone, which the diagram cannot show. */
function SinceSummary({
  since,
  label,
  onSelect,
}: {
  since: Since;
  label: (id: string) => string;
  onSelect: (s: Selection) => void;
}): React.JSX.Element {
  const { cmp, commit } = since;
  const removedBoxes = cmp.boxes.filter((b) => b.change === "removed");
  const removed = cmp.exchanges.filter((x) => x.change === "removed");
  const added = cmp.boxes.filter((b) => b.change === "added");
  const empty = cmp.boxes.length + cmp.exchanges.length + cmp.changed.length + cmp.inside.length === 0;
  return (
    <section className="since">
      <h3>
        Since <code>{commit.short}</code>
      </h3>
      <p className="ev">{commit.title}</p>
      {empty ? (
        <p className="kind">Nothing shown here differs. Open boxes to look inside them.</p>
      ) : (
        <>
          <p className="kind">{sinceSentence(cmp)}</p>
          {added.map((b) => (
            <p key={b.id} className="ev">
              <span className="since-badge">new</span>{" "}
              <button
                className="link"
                onClick={() => {
                  onSelect({ kind: "box", id: b.id });
                }}
              >
                {b.label}
              </button>
            </p>
          ))}
          {cmp.inside.map((id) => (
            <p key={id} className="ev">
              <span className="since-badge inside">changed inside</span>{" "}
              <button
                className="link"
                onClick={() => {
                  onSelect({ kind: "box", id });
                }}
              >
                {label(id)}
              </button>
            </p>
          ))}
          {(removedBoxes.length > 0 || removed.length > 0) && <p className="kind">Gone since then</p>}
          {removedBoxes.map((b) => (
            <p key={b.id} className="ev gone">
              {b.label} <small>{b.kind}</small>
            </p>
          ))}
          {removed.map((x, i) => {
            const [a, b] = edgeLabel(x.was_given, x.was_got);
            return (
              <p key={i} className="ev gone">
                {label(x.asker)} → {label(x.answerer)}
                <br />
                <code>
                  {a} {b}
                </code>
              </p>
            );
          })}
        </>
      )}
    </section>
  );
}

function Inspector({
  view,
  sel,
  boxOf,
  onSelect,
}: {
  view: View;
  sel: Selection;
  boxOf: Map<string, VisibleBox>;
  onSelect: (s: Selection) => void;
}): React.JSX.Element {
  const ui = useUi();
  const label = (id: string): string => boxOf.get(id)?.label ?? id;
  const traced = ui.trace;
  const traceBlock = traced && (
    <section className="tracing">
      <h3>
        Tracing <code className="m-datum">{traced.datum}</code>
      </h3>
      {ui.madeAt(traced.datum) && <p className="ev">made at {ui.madeAt(traced.datum)}</p>}
      <RenameDatum key={traced.datum} datum={traced.datum} />
      <p className="kind">Made from</p>
      <DataSet items={traced.path.upstream} max={50} />
      <p className="kind">Becomes</p>
      <DataSet items={traced.path.downstream} max={50} />
      <p>
        <button
          className="act ghost"
          onClick={() => {
            ui.pickDatum(traced.datum);
          }}
        >
          Stop tracing
        </button>
      </p>
    </section>
  );
  const sinceBlock = ui.since && <SinceSummary since={ui.since} label={label} onSelect={onSelect} />;
  if (!sel) {
    return (
      <aside>
        {traceBlock}
        {sinceBlock}
        <h2>{view.actors.length > 0 ? "Use case" : "Nothing selected"}</h2>
        {view.actors.map((a) => (
          <p key={a} className="ev">
            {a}
          </p>
        ))}
        <p className="kind">
          Select a box or a line. Open a box with its Open button or by double-clicking it. Click a datum to trace its path.
        </p>
      </aside>
    );
  }
  if (sel.kind === "exchange") {
    const x = view.exchanges.find((e) => e.id === sel.id);
    if (!x) return <aside>{traceBlock}</aside>;
    return (
      <aside>
        {traceBlock}
        <h2>Exchange</h2>
        <p className="kind">
          <button
            className="link"
            onClick={() => {
              onSelect({ kind: "box", id: x.asker });
            }}
          >
            {label(x.asker)}
          </button>{" "}
          asks{" "}
          <button
            className="link"
            onClick={() => {
              onSelect({ kind: "box", id: x.answerer });
            }}
          >
            {label(x.answerer)}
          </button>
        </p>
        {x.when && (
          <p className="ann cond">
            Only when <code>{x.when}</code>
          </p>
        )}
        <h3>Given</h3>
        <DataSet items={x.given} max={100} />
        <h3>Got back</h3>
        <DataSet items={x.got} max={100} />
        <CodePlaces target={{ kind: "line", asker: x.asker, answerer: x.answerer }} />
      </aside>
    );
  }
  const b = boxOf.get(sel.id);
  if (!b) return <aside>{traceBlock}</aside>;
  const notes = ui.notesOf.get(b.id) ?? [];
  const gaps = ui.gapsOf.get(b.id) ?? [];
  const asks = view.exchanges.filter((x) => x.asker === b.id);
  const answers = view.exchanges.filter((x) => x.answerer === b.id);
  const names = view.names.filter((n) => n.locals.some(([box]) => box === b.id));
  const exchangeList = (xs: Exchange[], other: (x: Exchange) => string): React.JSX.Element => (
    <div className="list">
      {xs.map((x) => (
        <button
          key={x.id}
          onClick={() => {
            onSelect({ kind: "exchange", id: x.id });
          }}
        >
          {label(other(x))}
          <small>
            Exchange {fmtSet(x.given)} For {fmtSet(x.got)}
          </small>
        </button>
      ))}
    </div>
  );
  return (
    <aside>
      {traceBlock}
      <h2>{b.label}</h2>
      <p className="kind">
        {b.kind}
        {countsFunctions(b.kind) ? ` · ${b.functions} functions` : ""}
      </p>
      <p className="ev">{b.id}</p>
      <CodePlaces target={{ kind: "box", id: b.id }} />
      {b.children > 0 && (
        <button
          className="act"
          onClick={() => {
            ui.toggle(b.id, !b.open);
          }}
        >
          {b.open ? "Close" : "Open"}
        </button>
      )}
      {notes.length > 0 && <h3>Annotations</h3>}
      {notes.map((n, i) => (
        <div key={i} className="ann">
          <NoteLine n={n} max={100} />
        </div>
      ))}
      {gaps.length > 0 && <h3>Gaps</h3>}
      {gaps.map((g, i) => (
        <p key={i} className="gap-line">
          {g}
        </p>
      ))}
      {asks.length > 0 && <h3>Asks</h3>}
      {exchangeList(asks, (x) => x.answerer)}
      {answers.length > 0 && <h3>Answers</h3>}
      {exchangeList(answers, (x) => x.asker)}
      {names.length > 0 && <h3>Local names</h3>}
      {names.map((n) => (
        <p key={n.datum} className="ev">
          {n.datum} is {n.locals.find(([box]) => box === b.id)?.[1]} here
        </p>
      ))}
    </aside>
  );
}

function Diagram(): React.JSX.Element {
  const flow = useReactFlow();
  const [project, setProject] = useState<Opened | null>(null);
  // Comparing with an earlier commit: the folder's commits (empty outside a repository),
  // the one chosen, and what differs from it.
  const [commits, setCommits] = useState<Commit[]>([]);
  const [sinceId, setSinceId] = useState("");
  const [since, setSince] = useState<Since | null>(null);
  useEffect(() => {
    setSinceId("");
    setCommits([]);
    if (!project) return;
    backend.commits().then(setCommits, () => {
      setCommits([]);
    });
  }, [project]);
  const [useCase, setUseCase] = useState<string>("");
  const [status, setStatus] = useState<string>("");
  const [busy, setBusy] = useState(false);
  const [view, setView] = useState<View | null>(null);
  const [open, setOpen] = useState<string[]>([]);
  const [placed, setPlaced] = useState<Map<string, Placed>>(new Map());
  const [sel, setSel] = useState<Selection>(null);
  const [trace, setTrace] = useState<Trace | null>(null);
  const [diag, setDiag] = useState<Diagnostics | null>(null);
  const [stale, setStale] = useState<string | null>(null);
  const [showDiag, setShowDiag] = useState(false);
  const [suggested, setSuggested] = useState<SuggestedUseCase[] | null>(null);
  const [showSuggest, setShowSuggest] = useState(false);
  const [mode, setMode] = useState<"diagram" | "outline">("diagram");
  const [changed, setChanged] = useState<Changes | null>(null);
  const changedTimer = useRef<number | undefined>(undefined);

  const fail = (e: unknown): void => {
    setStatus(`Error: ${String(e)}`);
  };

  // What to show after a layout: everything, or the box just opened. The layout gives
  // every size, so this needs no measuring.
  const fitTo = useRef<string | null | undefined>(undefined);
  const stageRef = useRef<HTMLDivElement>(null);
  // A camera to restore instead of fitting, once the nodes are in.
  const restoreCamera = useRef<Camera | null>(null);
  const show = useCallback(async (v: View, o: string[], focus?: string, keep = false) => {
    const p = await layout(v);
    setView(v);
    setOpen(o);
    setPlaced(p);
    // After a source change the camera, selection and trace stay where they were.
    if (!keep) {
      setTrace(null);
      fitTo.current = focus ?? null;
    }
  }, []);
  useEffect(() => {
    if (fitTo.current === undefined || placed.size === 0 || !view) return;
    const cam = restoreCamera.current;
    if (cam) {
      restoreCamera.current = null;
      fitTo.current = undefined;
      requestAnimationFrame(() => void flow.setViewport(cam));
      return;
    }
    const focus = fitTo.current;
    fitTo.current = undefined;
    const rect = focusRect(view, placed, focus);
    // After React Flow has taken the new nodes.
    const shot = shotOf(rect, stageRef.current?.getBoundingClientRect() ?? null, focus !== null);
    requestAnimationFrame(() => {
      if ("camera" in shot) void flow.setViewport(shot.camera, { duration: 250 });
      else void flow.fitBounds(shot.fit, { padding: 0.08, duration: 250 });
    });
  }, [placed, view, flow]);

  const runCase = useCallback(
    async (id: string) => {
      setUseCase(id);
      setBusy(true);
      setStatus("Analyzing…");
      if (id === SYSTEM_CASE) {
        try {
          const s = await backend.systemView();
          await show(s.view, s.open);
          setSel(null);
          setDiag(null);
          setStale(null);
          const n = s.view.boxes.filter((b) => b.kind === "usecase").length;
          setStatus(`System · ${n} use cases · open one to see its own diagram`);
        } catch (e) {
          fail(e);
        } finally {
          setBusy(false);
        }
        return;
      }
      try {
        const a: Analyzed = await backend.analyze(id);
        // Back where this use case was left: camera and selection (design: Persistence).
        restoreCamera.current = asCamera(parseJson(a.saved?.camera));
        await show(a.view, a.open);
        setSel(asSelection(parseJson(a.saved?.selection)));
        setStatus(`Tier ${a.tier} · ${a.millis} ms`);
        setDiag(a.diagnostics);
        const b = a.diagnostics.broken.at(0);
        setStale(b ? `${b.file}:${b.line} does not parse (${b.message}); the diagram may be incomplete` : null);
      } catch (e) {
        fail(e);
      } finally {
        setBusy(false);
      }
    },
    [show],
  );

  const opened = useCallback(
    (p: Opened | null) => {
      if (!p) return;
      setProject(p);
      setView(null);
      setStatus(p.problem ?? "");
      if (p.cases.length > 0) void runCase(p.last_case ?? p.cases[0].id);
    },
    [runCase],
  );

  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    backend.startup().then(opened, fail);
  }, [opened]);

  // A saved file re-analyzes the use case on screen; redraw it with the same boxes open.
  const latest = useRef({ open, trace, sel, view });
  latest.current = { open, trace, sel, view };
  useEffect(() => {
    const onUpdate = async (u: Updated): Promise<void> => {
      if (u.diagnostics) setDiag(u.diagnostics);
      // A file mid-edit: the last good diagram stays, marked stale (design: Edge cases).
      if (u.stale && u.problem) {
        setStale(u.problem);
        setStatus("Showing the last good diagram");
        return;
      }
      if (u.problem) {
        setStatus(`Not updated: ${u.problem}`);
        return;
      }
      setStale(null);
      try {
        const s = await backend.refresh(latest.current.open);
        const before = latest.current.view;
        await show(s.view, s.open, undefined, true);
        // What the save changed pulses, then fades (design: Live updates).
        if (before) {
          const c = changes(before, s.view);
          window.clearTimeout(changedTimer.current);
          setChanged(c.boxes.size + c.exchanges.size > 0 ? c : null);
          changedTimer.current = window.setTimeout(() => {
            setChanged(null);
          }, 4000);
        }
        const t = latest.current.trace;
        setTrace(t ? { datum: t.datum, path: await backend.datumPath(s.open, t.datum) } : null);
        setStatus(`Updated ${new Date().toLocaleTimeString()} · Tier ${u.tier} · ${u.millis} ms`);
      } catch (e) {
        fail(e);
      }
    };
    const off = backend.onUpdated((u) => {
      void onUpdate(u);
    });
    return (): void => {
      void off.then((f) => {
        f();
      });
    };
  }, [show]);

  // Remember the view on screen, a moment after it stops changing.
  const saveTimer = useRef<number | undefined>(undefined);
  const saveSoon = useCallback(() => {
    window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      const vp = flow.getViewport();
      void backend
        .saveView({
          open: latest.current.open,
          camera: JSON.stringify({ x: vp.x, y: vp.y, zoom: vp.zoom }),
          selection: latest.current.sel ? JSON.stringify(latest.current.sel) : null,
        })
        .catch(() => {});
    }, 400);
  }, [flow]);
  useEffect(() => {
    if (view) saveSoon();
  }, [open, sel, view, saveSoon]);

  const toggle = useCallback(
    async (id: string, opening: boolean) => {
      // In the system view a use case opens as its own diagram.
      if (id.startsWith("case:")) {
        if (opening) void runCase(id.slice("case:".length));
        return;
      }
      try {
        const s = await backend.toggle(open, id, opening);
        await show(s.view, s.open, opening ? id : undefined);
        setSel({ kind: "box", id });
      } catch (e) {
        fail(e);
      }
    },
    [open, show, runCase],
  );

  const pickDatum = useCallback(
    async (d: string) => {
      // Labels in the system view are each use case's own: there is no one path to trace.
      if (useCase === SYSTEM_CASE) return;
      if (trace?.datum === d) {
        setTrace(null);
        return;
      }
      try {
        setTrace({ datum: d, path: await backend.datumPath(open, d) });
      } catch (e) {
        fail(e);
      }
    },
    [open, trace, useCase],
  );

  const rename = useCallback(
    async (datum: string, name: string) => {
      try {
        const r = await backend.rename(open, datum, name);
        await show(r.shown.view, r.shown.open, undefined, true);
        const label = r.label ?? datum;
        setTrace({ datum: label, path: await backend.datumPath(r.shown.open, label) });
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [open, show],
  );

  const boxOf = useMemo(() => new Map((view?.boxes ?? []).map((b) => [b.id, b])), [view]);

  // Search: the system view's boxes are all on screen, so it is searched here; a use case
  // asks Rust, which knows the boxes inside closed ones too.
  const find = useCallback(
    async (q: string): Promise<Hit[]> => {
      if (useCase !== SYSTEM_CASE) return backend.search(q);
      return searchBoxes(view?.boxes ?? [], q);
    },
    [useCase, view],
  );
  // The comparison follows the view: each open, close or re-analysis asks again.
  useEffect(() => {
    const commit = commits.find((c) => c.id === sinceId);
    if (!commit || !view || !useCase || useCase === SYSTEM_CASE) {
      setSince(null);
      return;
    }
    let live = true;
    backend.compare(commit.id, open).then(
      (cmp) => {
        if (live) setSince(sinceOf(commit, cmp));
      },
      (e: unknown) => {
        if (!live) return;
        setSince(null);
        setSinceId("");
        fail(e);
      },
    );
    return (): void => {
      live = false;
    };
  }, [sinceId, commits, view, open, useCase]);
  const kinds = useRef(new Map<string, BoxKind>());
  for (const b of view?.boxes ?? []) kinds.current.set(b.id, b.kind);
  const kindOf = useCallback((id: string) => kindOfId(id, kinds.current), []);
  const jump = useCallback(
    async (h: Hit) => {
      try {
        if (useCase === SYSTEM_CASE) {
          setSel({ kind: "box", id: h.box });
          fitTo.current = h.box;
          setPlaced((p) => new Map(p));
          return;
        }
        const s = await backend.reveal(open, h.box);
        await show(s.view, s.open, h.box);
        setSel({ kind: "box", id: h.box });
        if (h.datum) setTrace({ datum: h.datum, path: await backend.datumPath(s.open, h.datum) });
      } catch (e) {
        fail(e);
      }
    },
    [useCase, open, show],
  );
  const ui: Ui = useMemo(() => {
    const at = new Map((view?.names ?? []).map((n) => [n.datum, n.at]));
    const madeAt = (d: string): string | null => at.get(d) ?? null;
    const selectedBox = sel?.kind === "box" ? sel.id : null;
    return {
      trace,
      mark: (d) => markOf(trace, d),
      pickDatum,
      toggle,
      ...boxFacts(view),
      madeAt,
      changed,
      rename,
      selectedBox,
      since,
      open,
    };
  }, [view, trace, pickDatum, toggle, changed, rename, sel, since, open]);

  // React Flow owns the node and edge state (it measures them); layout replaces them.
  const [nodes, setNodes, onNodesChange] = useNodesState<BoxNode>([]);
  const [edges, setEdges, onEdgesChange] = useEdgesState<XEdge>([]);
  useEffect(() => {
    if (!view) {
      setNodes([]);
      return;
    }
    // Parents before children, as React Flow needs.
    const out: BoxNode[] = [];
    const kids = groupBy(view.boxes, (b) => b.parent);
    const add = (b: VisibleBox): void => {
      const p = placed.get(b.id);
      if (!p) return;
      out.push({
        id: b.id,
        type: "box",
        position: { x: p.x, y: p.y },
        parentId: b.parent ?? undefined,
        data: { box: b },
        style: { width: p.w, height: p.h },
        draggable: false,
        connectable: false,
      });
      for (const c of kids.get(b.id) ?? []) add(c);
    };
    for (const b of kids.get(null) ?? []) add(b);
    const labels = placeLabels(view, placed);
    setNodes(out);
    setEdges(
      view.exchanges.map((x) => ({
        id: `x${x.id}`,
        source: x.asker,
        target: x.answerer,
        type: "exchange",
        data: {
          x,
          at: labels.get(x.id),
          onPick: (id: number): void => {
            setSel({ kind: "exchange", id });
          },
        },
        markerEnd: { type: MarkerType.ArrowClosed, width: 16, height: 16 },
      })),
    );
  }, [view, placed, setNodes, setEdges]);

  // The view on screen, as Markdown with Mermaid, an SVG of this layout, or JSON.
  const exportAs = async (format: "mermaid" | "svg" | "json"): Promise<void> => {
    if (!view) return;
    const boxes = [...absolute(view, placed).values()];
    const labels = [...placeLabels(view, placed)].map(([id, at]) => ({ id, x: at.x, y: at.y }));
    try {
      const name = await backend.exportView(format, open, boxes, labels);
      if (name) setStatus(`Exported ${name}`);
    } catch (e) {
      fail(e);
    }
  };

  // Named, so a use case can find it by name: `site = "App.tsx:openFolder"`.
  const openFolder = (): Promise<void> => backend.openProject().then(opened, fail);

  const findUseCases = useCallback(async () => {
    setShowSuggest(true);
    setShowDiag(false);
    setSuggested(null);
    try {
      setSuggested(await backend.suggestUseCases());
    } catch (e) {
      setShowSuggest(false);
      fail(e);
    }
  }, []);
  const addUseCase = useCallback(
    async (id: string) => {
      try {
        const p = await backend.addUseCase(id);
        setShowSuggest(false);
        setProject(p);
        setStatus(p.problem ?? "");
        if (p.cases.some((c) => c.id === id)) void runCase(id);
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [runCase],
  );
  const path = sel?.kind === "box" ? crumbs(sel.id, boxOf) : [];

  return (
    <UiContext.Provider value={ui}>
      <header className="top">
        <h1>Flowmap</h1>
        <span className="meta">{project ? project.name : "No folder open"}</span>
        {project && project.cases.length > 0 && (
          <select value={useCase} disabled={busy} onChange={(e) => void runCase(e.target.value)} aria-label="Use case">
            {project.cases.length > 1 && <option value={SYSTEM_CASE}>System: all use cases</option>}
            {project.cases.map((c) => (
              <option key={c.id} value={c.id}>
                {c.title}
              </option>
            ))}
          </select>
        )}
        <span className="grow" />
        {view && useCase !== SYSTEM_CASE && (
          <select
            className="export"
            value=""
            aria-label="Export"
            onChange={(e) => void exportAs(e.target.value as "mermaid" | "svg" | "json")}
          >
            <option value="" disabled>
              Export…
            </option>
            <option value="mermaid">Mermaid (Markdown)</option>
            <option value="svg">SVG image</option>
            <option value="json">JSON</option>
          </select>
        )}
        {project && (
          <button className="act ghost" disabled={busy} onClick={() => void findUseCases()}>
            Find use cases
          </button>
        )}
        <button
          className="act"
          disabled={busy}
          onClick={() => {
            void openFolder();
          }}
        >
          Open folder…
        </button>
      </header>
      <nav className="bar2">
        <div className="crumbs">
          {path.map((b, i) => (
            <span key={b.id}>
              {i > 0 && <b> › </b>}
              <button
                onClick={() => {
                  setSel({ kind: "box", id: b.id });
                }}
              >
                {b.label}
              </button>
            </span>
          ))}
        </div>
        {view && <SearchBox find={find} kindOf={kindOf} onJump={(h) => void jump(h)} />}
        {view && commits.length > 0 && useCase !== SYSTEM_CASE && (
          <label className="since-pick">
            <span>Compare with</span>
            <select
              value={sinceId}
              onChange={(e) => {
                setSinceId(e.target.value);
              }}
            >
              <option value="">nothing</option>
              {commits.map((c, i) => (
                <option key={c.id} value={c.id}>
                  {c.short} {i === 0 ? "(checked out) " : ""}
                  {c.title.length > 48 ? `${c.title.slice(0, 47)}…` : c.title}
                </option>
              ))}
            </select>
          </label>
        )}
        <span className="status">{status}</span>
        {stale && (
          <button
            className="badge"
            title={stale}
            onClick={() => {
              setShowDiag(true);
            }}
          >
            Stale
          </button>
        )}
        {view && (
          <span className="modes" role="group" aria-label="Show as">
            <button
              className="act ghost small"
              aria-pressed={mode === "diagram"}
              onClick={() => {
                setMode("diagram");
              }}
            >
              Diagram
            </button>
            <button
              className="act ghost small"
              aria-pressed={mode === "outline"}
              onClick={() => {
                setMode("outline");
              }}
            >
              Outline
            </button>
          </span>
        )}
        {diag && (
          <button
            className="act ghost small"
            aria-pressed={showDiag}
            onClick={() => {
              setShowDiag((s) => !s);
            }}
          >
            Diagnostics
          </button>
        )}
      </nav>
      <main>
        <div
          className="stage"
          ref={stageRef}
          tabIndex={-1}
          onKeyDown={(e) => {
            if (e.key === "Enter" && sel?.kind === "box") {
              const b = boxOf.get(sel.id);
              if (b && b.children > 0) void toggle(b.id, !b.open);
            }
            if (e.key === "Escape") setTrace(null);
          }}
        >
          {view && mode === "outline" ? (
            <Outline view={view} sel={sel} boxOf={boxOf} onSelect={setSel} onToggle={(id, o) => void toggle(id, o)} />
          ) : view ? (
            <ReactFlow
              nodes={nodes}
              edges={edges}
              onNodesChange={onNodesChange}
              onEdgesChange={onEdgesChange}
              nodeTypes={nodeTypes}
              edgeTypes={edgeTypes}
              nodesDraggable={false}
              nodesConnectable={false}
              elementsSelectable
              onNodeClick={(_, n) => {
                setSel({ kind: "box", id: n.id });
              }}
              onEdgeClick={(_, e) => {
                setSel({ kind: "exchange", id: (e.data as XData).x.id });
              }}
              onPaneClick={() => {
                setSel(null);
              }}
              onMoveEnd={saveSoon}
              zoomOnDoubleClick={false}
              minZoom={0.05}
              maxZoom={2.5}
              proOptions={{ hideAttribution: true }}
            />
          ) : (
            <div className="empty">
              {project?.problem ? (
                <>
                  <h2>No use cases here</h2>
                  <p>{project.problem}.</p>
                  <p>
                    <button className="act" onClick={() => void findUseCases()}>
                      Find use cases in the code
                    </button>
                  </p>
                  <p>
                    Or add <code>.flowmap/use-cases.toml</code> with one table per use case: <code>source</code>, <code>tsconfig</code>,{" "}
                    <code>entry</code>, <code>actor</code>, and optionally <code>event</code> and <code>site</code>.
                  </p>
                </>
              ) : (
                <>
                  <h2>Open a folder to see how its data flows</h2>
                  <p>Flowmap reads the code and never runs it.</p>
                </>
              )}
            </div>
          )}
        </div>
        {showSuggest ? (
          <SuggestionsPanel
            found={suggested}
            onAdd={addUseCase}
            onClose={() => {
              setShowSuggest(false);
            }}
          />
        ) : showDiag && diag ? (
          <DiagnosticsPanel
            diag={diag}
            view={view}
            stale={stale}
            onClose={() => {
              setShowDiag(false);
            }}
          />
        ) : view ? (
          <Inspector view={view} sel={sel} boxOf={boxOf} onSelect={setSel} />
        ) : (
          <aside />
        )}
      </main>
    </UiContext.Provider>
  );
}

export function App(): React.JSX.Element {
  return (
    <ReactFlowProvider>
      <Diagram />
    </ReactFlowProvider>
  );
}
