import { ReactFlowProvider } from "@xyflow/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { backend } from "./backend";
import { Canvas } from "./components/Canvas";
import { EmptyState } from "./components/EmptyState";
import { Outline } from "./components/Outline";
import { DiagnosticsPanel } from "./components/panels/DiagnosticsPanel";
import { Inspector } from "./components/panels/Inspector";
import { SuggestionsPanel } from "./components/panels/SuggestionsPanel";
import { SYSTEM_CASE, TopBar, type ExportFormat } from "./components/TopBar";
import { ViewBar, type Mode } from "./components/ViewBar";
import { useCamera } from "./hooks/useCamera";
import { useChangePulse } from "./hooks/useChangePulse";
import { useComparison } from "./hooks/useComparison";
import { useSaveView } from "./hooks/useSaveView";
import { absolute, changes, layout, placeLabels, type Placed } from "./layout";
import { boxFacts, crumbs, kindOfId } from "./model/boxes";
import { asCamera, asSelection, parseJson } from "./model/saved";
import { searchBoxes } from "./model/search";
import { markOf, type Selection, type Trace } from "./model/selection";
import type { BoxKind, Diagnostics, Hit, Opened, SuggestedUseCase, Updated, View } from "./types";
import { UiContext, type Ui } from "./ui";

/** A use case's box in the system view opens that use case. */
const CASE_PREFIX = "case:";

/** The window: a project, one of its use cases on the stage, and the side panel. */
function Workspace(): React.JSX.Element {
  const [project, setProject] = useState<Opened | null>(null);
  const [useCase, setUseCase] = useState("");
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  const [view, setView] = useState<View | null>(null);
  const [open, setOpen] = useState<readonly string[]>([]);
  const [placed, setPlaced] = useState<ReadonlyMap<string, Placed>>(new Map());
  const [sel, setSel] = useState<Selection>(null);
  const [trace, setTrace] = useState<Trace | null>(null);
  const [diag, setDiag] = useState<Diagnostics | null>(null);
  const [stale, setStale] = useState<string | null>(null);
  const [showDiag, setShowDiag] = useState(false);
  const [suggested, setSuggested] = useState<SuggestedUseCase[] | null>(null);
  const [showSuggest, setShowSuggest] = useState(false);
  const [mode, setMode] = useState<Mode>("diagram");
  const { changed, pulse } = useChangePulse();
  const camera = useCamera(view, placed);
  const { frameNext, frameNow, restoreNext } = camera;
  const inSystem = useCase === SYSTEM_CASE;

  const fail = useCallback((e: unknown): void => {
    setStatus(`Error: ${String(e)}`);
  }, []);
  const comparing = useComparison(project, view, open, useCase !== "" && !inSystem, fail);
  const saveSoon = useSaveView(view, open, sel);

  /** Lays out a view and shows it; after a source change (`keep`) the camera, selection and trace stay. */
  const show = useCallback(
    async (v: View, o: readonly string[], focus?: string, keep = false) => {
      const p = await layout(v);
      setView(v);
      setOpen(o);
      setPlaced(p);
      if (!keep) {
        setTrace(null);
        frameNext(focus ?? null);
      }
    },
    [frameNext],
  );

  const runCase = useCallback(
    async (id: string) => {
      setUseCase(id);
      setBusy(true);
      setStatus("Analyzing…");
      try {
        if (id === SYSTEM_CASE) {
          const s = await backend.systemView();
          await show(s.view, s.open);
          setSel(null);
          setDiag(null);
          setStale(null);
          const n = s.view.boxes.filter((b) => b.kind === "usecase").length;
          setStatus(`System · ${n} use cases · open one to see its own diagram`);
          return;
        }
        const a = await backend.analyze(id);
        // Back where this use case was left: camera and selection (design: Persistence).
        restoreNext(asCamera(parseJson(a.saved?.camera)));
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
    [show, restoreNext, fail],
  );

  const opened = useCallback(
    (p: Opened | null) => {
      if (!p) return;
      setProject(p);
      setView(null);
      setStatus(p.problem ?? "");
      const first = p.cases.at(0);
      if (first) void runCase(p.last_case ?? first.id);
    },
    [runCase],
  );

  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    backend.startup().then(opened, fail);
  }, [opened, fail]);

  // A saved file re-analyzes the use case on screen; redraw it with the same boxes open.
  const latest = useRef({ open, trace, view });
  latest.current = { open, trace, view };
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
        if (before) pulse(changes(before, s.view));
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
  }, [show, pulse, fail]);

  const toggle = useCallback(
    async (id: string, opening: boolean) => {
      // In the system view a use case opens as its own diagram.
      if (id.startsWith(CASE_PREFIX)) {
        if (opening) void runCase(id.slice(CASE_PREFIX.length));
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
    [open, show, runCase, fail],
  );

  const pickDatum = useCallback(
    async (d: string) => {
      // Labels in the system view are each use case's own: there is no one path to trace.
      if (inSystem) return;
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
    [open, trace, inSystem, fail],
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
    async (q: string): Promise<Hit[]> => (inSystem ? searchBoxes(view?.boxes ?? [], q) : backend.search(q)),
    [inSystem, view],
  );
  // The kinds of every box seen, for hits inside closed boxes.
  const kinds = useRef(new Map<string, BoxKind>());
  for (const b of view?.boxes ?? []) kinds.current.set(b.id, b.kind);
  const kindOf = useCallback((id: string) => kindOfId(id, kinds.current), []);
  const jump = useCallback(
    async (h: Hit) => {
      try {
        if (inSystem) {
          setSel({ kind: "box", id: h.box });
          frameNow(h.box);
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
    [inSystem, open, show, frameNow, fail],
  );

  const ui: Ui = useMemo(() => {
    const at = new Map((view?.names ?? []).map((n) => [n.datum, n.at]));
    return {
      ...boxFacts(view),
      trace,
      mark: (d) => markOf(trace, d),
      pickDatum,
      toggle,
      madeAt: (d) => at.get(d) ?? null,
      changed,
      rename,
      selectedBox: sel?.kind === "box" ? sel.id : null,
      since: comparing.since,
      open,
    };
  }, [view, trace, pickDatum, toggle, changed, rename, sel, comparing.since, open]);

  // The view on screen, as Markdown with Mermaid, an SVG of this layout, or JSON.
  const exportAs = async (format: ExportFormat): Promise<void> => {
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

  // Named, so a use case can find it by name (`.flowmap/use-cases.toml`, site `App.tsx:openFolder`).
  const openFolder = (): void => {
    backend.openProject().then(opened, fail);
  };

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
  }, [fail]);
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
  const selectBox = (id: string): void => {
    setSel({ kind: "box", id });
  };

  return (
    <UiContext.Provider value={ui}>
      <TopBar
        project={project}
        useCase={useCase}
        busy={busy}
        canExport={view !== null && !inSystem}
        onPickCase={(id) => void runCase(id)}
        onExport={(f) => void exportAs(f)}
        onFindUseCases={() => void findUseCases()}
        onOpenFolder={openFolder}
      />
      <ViewBar
        path={sel?.kind === "box" ? crumbs(sel.id, boxOf) : []}
        onCrumb={selectBox}
        search={view ? { find, kindOf, onJump: (h) => void jump(h) } : null}
        comparing={view && !inSystem ? comparing : null}
        status={status}
        stale={stale}
        onStale={() => {
          setShowDiag(true);
        }}
        mode={view ? mode : null}
        onMode={setMode}
        diagnostics={diag ? showDiag : null}
        onDiagnostics={() => {
          setShowDiag((s) => !s);
        }}
      />
      <main>
        <div
          className="stage"
          ref={camera.stageRef}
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
            <Canvas view={view} placed={placed} onSelect={setSel} onMoveEnd={saveSoon} />
          ) : (
            <EmptyState problem={project?.problem ?? null} onFindUseCases={() => void findUseCases()} />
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
      <Workspace />
    </ReactFlowProvider>
  );
}
