import { ReactFlowProvider } from "@xyflow/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { backend } from "./backend";
import { Canvas } from "./components/Canvas";
import { EmptyState } from "./components/EmptyState";
import { Outline } from "./components/Outline";
import { CatalogPanel } from "./components/panels/CatalogPanel";
import { DiagnosticsPanel } from "./components/panels/DiagnosticsPanel";
import { Inspector } from "./components/panels/Inspector";
import { RepairPanel } from "./components/panels/RepairPanel";
import { StartPanel } from "./components/panels/StartPanel";
import { SuggestionsPanel } from "./components/panels/SuggestionsPanel";
import { TeachPanel } from "./components/panels/TeachPanel";
import { UseCasePanel } from "./components/panels/UseCasePanel";
import type { ExportFormat } from "./components/ExportMenu";
import { SidePanel } from "./components/SidePanel";
import { StatusStrip, type Status } from "./components/StatusStrip";
import { SYSTEM_CASE, TopBar, type Mode, type UpdateItems } from "./components/TopBar";
import { UpdateBanner } from "./components/UpdateBanner";
import { checkReport, useAppUpdate, type UpdateApi } from "./hooks/useAppUpdate";
import { useCamera } from "./hooks/useCamera";
import { useCatalog } from "./hooks/useCatalog";
import { useChangePulse } from "./hooks/useChangePulse";
import { useComparison } from "./hooks/useComparison";
import { usePanel } from "./hooks/usePanel";
import { useSaveView } from "./hooks/useSaveView";
import { useRanking } from "./hooks/useRanking";
import { useSuggestions } from "./hooks/useSuggestions";
import { useTeaching } from "./hooks/useTeaching";
import { useTrying } from "./hooks/useTrying";
import { absolute, changes, layout, type Placed, type Route } from "./layout";
import { linksOf } from "./model/links";
import { boxFacts, kindOfId } from "./model/boxes";
import { afterRemoving, isSuperseded, mustRun, systemStatus } from "./model/cases";
import { claim, claimSystem, openedScreen, peek, sameScreen, savePaused } from "./model/drawing";
import { keepsItsKeys } from "./model/keys";
import { asCamera, asSelection, parseJson } from "./model/saved";
import { searchBoxes } from "./model/search";
import { callOf, formOf } from "./model/catalog";
import { actorChoices, canStartOn, draftFor, type Starting } from "./model/start";
import { pickToggle } from "./model/groups";
import { GroupPanel } from "./components/panels/GroupPanel";
import {
  afterRemove,
  afterRemoveSuperseded,
  attention,
  begun,
  broken,
  endsOnSave,
  isRepairKey,
  keyOffers,
  newestOnly,
  repairKey,
  rerunsAfterRepoint,
  restoreIfOwned,
  staleRepair,
} from "./model/upkeep";
import { actorsOf, unknownOf } from "./model/teach";
import { markOf, shownTrace, type Selection, type Trace } from "./model/selection";
import { comparable, marksUnknown } from "./model/since";
import type {
  BoxKind,
  CatalogRow,
  Diagnostics,
  GroupDraft,
  GroupEdit,
  GroupProblem,
  Health,
  Draft,
  Hit,
  Opened,
  Repoint,
  Shown,
  StartFrom,
  Toggle,
  UnknownCall,
  Updated,
  UpdateSettings,
  View,
} from "./types";
import { UiContext, type Ui } from "./ui";

/** What the side panel shows. */
type Panel = "inspector" | "suggest" | "diagnostics" | "teach" | "catalog" | "start" | "usecase" | "repair" | "group";

/** Boxes picked for a group, in the use case they were picked in. */
interface Picked {
  readonly useCase: string;
  readonly ids: readonly string[];
}

/** The group panel (design: Groups): for which parent, editing which group, and its draft once read. */
interface Grouping {
  readonly useCase: string;
  readonly ticked: readonly string[];
  readonly draft: GroupDraft | null;
  readonly problem: string | null;
}

const NONE_PICKED: Picked = { useCase: "", ids: [] };

/**
 * What a redraw after a saved file let go: whether a try or a preview, and the boxes open and the
 * selection before a try (undefined: no try went, the selection stays).
 */
interface Dropped extends Leftover {
  readonly dropped: boolean;
}

/** A dropped try's or preview's diagram still on screen: the boxes to redraw with, the selection to put back. */
interface Leftover {
  readonly open: readonly string[] | null;
  readonly sel: Selection | undefined;
}

/** A use case's box in the system view opens that use case. */
const CASE_PREFIX = "case:";

/** Trying a suggestion, or a repair by its key (design: Teaching Flowmap): one canvas preview at a time. */
const TRY_API = {
  trySuggestion: (id: string, open: readonly string[], toggle: Toggle | null): Promise<Shown> => {
    return isRepairKey(id) ? backend.tryRepair(id, open, toggle) : backend.trySuggestion(id, open, toggle);
  },
  stopTrying: backend.stopTrying,
};

/** Where the update checks and installs go. */
const UPDATE_API: UpdateApi = { check: backend.checkUpdate, install: backend.installUpdate };

/** The window: a project, one of its use cases on the stage, and the side panel. */
function Workspace(): React.JSX.Element {
  const [project, setProject] = useState<Opened | null>(null);
  const [useCase, setUseCase] = useState("");
  const [status, setStatus] = useState<Status>({ text: "", tone: "info" });
  const say = useCallback((text: string): void => {
    setStatus({ text, tone: "info" });
  }, []);
  const [busy, setBusy] = useState(false);
  const [view, setView] = useState<View | null>(null);
  const [open, setOpen] = useState<readonly string[]>([]);
  const [placed, setPlaced] = useState<ReadonlyMap<string, Placed>>(new Map());
  const [routes, setRoutes] = useState<ReadonlyMap<string, Route>>(new Map());
  const [sel, setSel] = useState<Selection>(null);
  const [picked, setPicked] = useState<Picked>(NONE_PICKED);
  const [grouping, setGrouping] = useState<Grouping | null>(null);
  // A click on the canvas's empty space lets go of the selection and of the boxes picked for a group.
  const selectOrClear = useCallback((s: Selection): void => {
    setSel(s);
    if (s === null) setPicked(NONE_PICKED);
  }, []);
  const [trace, setTrace] = useState<Trace | null>(null);
  const [diag, setDiag] = useState<Diagnostics | null>(null);
  const [stale, setStale] = useState<string | null>(null);
  const [panel, setPanel] = useState<Panel>("inspector");
  const [groupProblems, setGroupProblems] = useState<readonly GroupProblem[]>([]);
  const [mode, setMode] = useState<Mode>("diagram");
  // A saved file's redraw is on its way: what is on screen until it lands may be a try's, never the use case's.
  const [redrawing, setRedrawing] = useState(false);
  // The system view is made again after a settings change: a try started now would be drawn over.
  const [redrawingSystem, setRedrawingSystem] = useState(false);
  const side = usePanel();
  // What no longer holds of the groups, read when Diagnostics opens and after each run while it is open.
  useEffect(() => {
    if (panel !== "diagnostics") return;
    let live = true;
    backend
      .groupProblems()
      .then((p): void => {
        if (live) setGroupProblems(p);
      })
      .catch((): void => {
        if (live) setGroupProblems([]);
      });
    return (): void => {
      live = false;
    };
  }, [panel, diag]);
  const { show: showSide } = side;
  // Find use cases, Diagnostics and Stale bring the side panel back when it is hidden, even when
  // their panel is already the chosen one (so setting it again changes nothing).
  const openPanel = useCallback(
    (p: Panel): void => {
      setPanel(p);
      showSide();
    },
    [showSide],
  );
  const { changed, pulse } = useChangePulse();
  const camera = useCamera(view, placed);
  const { frameNext, frameNow, restoreNext } = camera;
  const inSystem = useCase === SYSTEM_CASE;

  const fail = useCallback((e: unknown): void => {
    setStatus({ text: `Error: ${String(e)}`, tone: "error" });
  }, []);
  /**
   * Lays out a view and shows it; after a source change (`keep`) the camera, selection and trace stay.
   * Nothing is set when `isCurrent` says the view was let go while it was laid out.
   */
  const show = useCallback(
    async (v: View, o: readonly string[], focus?: string, keep = false, isCurrent: () => boolean = () => true) => {
      const l = await layout(v);
      if (!isCurrent()) return;
      setView(v);
      setOpen(o);
      setPlaced(l.boxes);
      setRoutes(l.routes);
      if (!keep) {
        setTrace(null);
        frameNext(focus ?? null);
      }
    },
    [frameNext],
  );

  // The project and use case on screen, kept ahead of renders: a settings event or a system view
  // still drawing reads them after an await.
  const shown = useRef({ project, useCase });
  shown.current = { project, useCase };
  // Bumped by each run and each system redraw after a settings change: only the newest one is drawn.
  const drawing = useRef(0);
  // Bumped by each run alone: the newest run, not one it overtook, says when it is no longer busy.
  const runs = useRef(0);

  // A preview keeps the camera and the boxes open where they are (design: Teaching Flowmap).
  const showKept = useCallback((v: View, o: readonly string[], current?: () => boolean) => show(v, o, undefined, true, current), [show]);
  const teach = useTeaching(backend, {
    view,
    open,
    show: showKept,
    enabled: useCase !== "" && !inSystem,
    scope: useCase,
    visible: panel === "teach" && side.panel.shown,
  });
  // A suggested use case tried before it is added takes the canvas (design: Teaching Flowmap).
  // Back with nothing shown before the try leaves the canvas empty.
  const clearCanvas = useCallback((): void => {
    setView(null);
    setOpen([]);
    setSel(null);
    setTrace(null);
  }, []);
  const showTried = useCallback(
    (v: View, o: readonly string[], isCurrent: () => boolean) => show(v, o, undefined, false, isCurrent),
    [show],
  );
  const trying = useTrying(TRY_API, { view, open, sel, select: setSel, show: showTried, clear: clearCanvas });
  const dropTry = trying.drop;
  const tryBack = trying.back;
  // A tried suggestion is not the saved use case: nothing compares it, and its boxes get no marks.
  const comparing = useComparison(project, view, open, comparable({ useCase, inSystem, tried: trying.tried }), fail);
  // What is saved is the use case's own view, never a try or a preview on top of it, nor what is
  // still on screen while another use case is analyzed (a dropped try stays there until then).
  // A dropped try's or preview's diagram is still on screen until the use case's own is drawn, with
  // the boxes to redraw it with (null: those on screen). Kept across runs: a newer one may inherit it.
  // Set only through `keepLeftover`: while one is held, saving waits too.
  const leftover = useRef<Leftover | null>(null);
  const [holdingLeftover, setHoldingLeftover] = useState(false);
  const keepLeftover = useCallback((l: Leftover | null): void => {
    leftover.current = l;
    setHoldingLeftover(l !== null);
  }, []);
  const saveSoon = useSaveView(
    view,
    open,
    sel,
    savePaused({ tried: trying.tried !== null, previewing: teach.previewing, busy, redrawing, redrawingSystem, leftover: holdingLeftover }),
  );

  // Starting a use case here: from a function's box (a search hit reveals one) or a function an
  // unknown call is handed. Not from a preview, whose analysis is not the one on screen.
  const [starting, setStarting] = useState<Starting | null>(null);
  const runCase = useCallback(
    async (id: string) => {
      const n = ++runs.current;
      // Now, not at the next render: a system view already on its way must see it was left.
      shown.current = { ...shown.current, useCase: id };
      // Another use case takes the canvas: a try on it goes, and so does a start begun on the one
      // before. The boxes a redraw kept were the old use case's; this run's analysis opens its own.
      if (dropTry() !== null) keepLeftover({ open: null, sel: undefined });
      setStarting(null);
      setPanel((p) => (p === "start" ? "inspector" : p));
      // A system redraw, or an earlier run, still on its way gives way to this run.
      const current = claim(drawing);
      // The diagram back before the switch: a failed one leaves it up, not an unsaved preview with no Back.
      // Callers do not wait for the run, so a failed redraw must not reject: the preview is let go
      // either way, and this run draws over whatever it left.
      if (teach.previewing) {
        await teach.back(current).catch(() => undefined);
        if (!current()) return;
      }
      setUseCase(id);
      setBusy(true);
      say("Analyzing…");
      try {
        if (id === SYSTEM_CASE) {
          const s = await backend.systemView();
          await show(s.view, s.open, undefined, false, current);
          if (!current()) return;
          keepLeftover(null);
          setSel(null);
          setDiag(null);
          setStale(null);
          say(systemStatus(s.view));
          return;
        }
        const a = await backend.analyze(id);
        // Overtaken: the newer run restores its own camera.
        if (!current()) return;
        // Back where this use case was left: camera and selection (design: Persistence).
        restoreNext(asCamera(parseJson(a.saved?.camera)));
        await show(a.view, a.open, undefined, false, current);
        if (!current()) return;
        keepLeftover(null);
        setSel(asSelection(parseJson(a.saved?.selection)));
        say(`Tier ${a.tier} · ${a.millis} ms`);
        setDiag(a.diagnostics);
        const b = a.diagnostics.broken.at(0);
        setStale(b ? `${b.file}:${b.line} does not parse (${b.message}); the diagram may be incomplete` : null);
      } catch (e) {
        // A newer run replaced this one and draws its own result.
        if (isSuperseded(e) || !current()) return;
        // A try's diagram is still on screen: clear it, so nothing of it is saved to this use case.
        if (leftover.current) {
          keepLeftover(null);
          clearCanvas();
        }
        fail(e);
      } finally {
        if (n === runs.current) setBusy(false);
      }
    },
    [show, restoreNext, say, fail, dropTry, clearCanvas, keepLeftover, teach.previewing, teach.back],
  );

  // Bumped each time a project opens: the catalog and Find use cases panels drop what they read for the
  // one before. `opens` is the same count, kept ahead of renders for a step that awaits.
  const [projectKey, setProjectKey] = useState(0);
  const opens = useRef(0);
  const { reset: resetTeaching } = teach;
  // The catalog panel (design: Teaching Flowmap): read when it opens, after each change to it,
  // and, while it is on screen, after each re-analysis or settings change (the counts move).
  const { list: catalog, refresh: readCatalog } = useCatalog(backend.catalogEntries, projectKey);
  // Find use cases' list: each suggestion's `added` follows the use cases, so it is read again on a settings change.
  const { list: suggested, find: findSuggestions } = useSuggestions(backend.suggestUseCases, projectKey);
  // Read by the backend's listeners, so they need not subscribe again when the panel changes.
  const panelNow = useRef(panel);
  panelNow.current = panel;
  const rereadCatalog = useCallback((): void => {
    if (panelNow.current === "catalog") readCatalog();
  }, [readCatalog]);
  // The list on screen stays until the new one lands.
  const rereadSuggestions = useCallback((): void => {
    if (panelNow.current === "suggest") findSuggestions(true).catch(fail);
  }, [findSuggestions, fail]);
  const opened = useCallback(
    (p: Opened | null) => {
      if (!p) return;
      dropTry();
      setProject(p);
      opens.current += 1;
      setProjectKey(opens.current);
      // The catalog, a teaching and a start in progress were the old project's. Nothing is redrawn:
      // the old project's diagram goes.
      setPanel("inspector");
      setStarting(null);
      resetTeaching();
      setView(null);
      keepLeftover(null);
      say(p.problem ?? "");
      // The preview goes with the old project: no later run puts that project's diagram back.
      teach.drop();
      const first = p.cases.at(0);
      if (first) {
        void runCase(p.last_case ?? first.id);
        return;
      }
      // No use case runs: a case added later with the old one's id is not taken for it.
      shown.current = { project: p, useCase: "" };
      setUseCase("");
    },
    [runCase, say, dropTry, keepLeftover, resetTeaching, teach.drop],
  );

  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    backend.startup().then(opened, fail);
  }, [opened, fail]);

  // In-app updates. Never by itself in `tauri dev`, where the running copy is not a release.
  const [updateSettings, setUpdateSettings] = useState<UpdateSettings | null>(null);
  useEffect(() => {
    backend.updateSettings().then(setUpdateSettings, () => {});
  }, []);
  const updates = useAppUpdate(UPDATE_API, (updateSettings?.auto_check ?? false) && !import.meta.env.DEV);
  // What a check someone asked for found, when there is nothing to install, goes to the status strip.
  const askedUpdate = useRef(false);
  const updateState = updates.state;
  useEffect(() => {
    if (!askedUpdate.current || !updateSettings) return;
    const report = checkReport(updateState, updateSettings.version);
    if (!report) return;
    setStatus(report.status);
    if (report.done) askedUpdate.current = false;
  }, [updateState, updateSettings]);
  const updateItems: UpdateItems | null = updateSettings && {
    version: updateSettings.version,
    autoCheck: updateSettings.auto_check,
    onCheck: (): void => {
      // The hook drops a check during an install; one counted here would report a later, automatic one.
      if (updates.state.status === "installing") return;
      askedUpdate.current = true;
      updates.check();
    },
    onAutoCheck: (on): void => {
      backend.setUpdateCheck(on).then(() => {
        setUpdateSettings({ ...updateSettings, auto_check: on });
        say(on ? "Flowmap will check for updates by itself" : "Flowmap will check for updates only when asked");
      }, fail);
    },
  };

  // A saved file re-analyzes the use case on screen; redraw it with the same boxes open. A
  // preview on screen gives way to it: whether one did, and the boxes open before a try.
  const dropPreview = useRef((): Dropped => ({ dropped: false, open: null, sel: undefined }));
  dropPreview.current = (): Dropped => {
    const previewed = teach.previewing;
    teach.drop();
    const kept = trying.drop();
    return { dropped: previewed || kept !== null, open: kept?.open ?? null, sel: kept?.sel };
  };
  const latest = useRef({ open, trace, view });
  latest.current = { open, trace, view };
  // The last saved file's redraw: an older one landing later draws nothing and settles nothing.
  const redraws = useRef(0);
  useEffect(() => {
    const onUpdate = async (u: Updated): Promise<void> => {
      if (u.diagnostics) setDiag(u.diagnostics);
      rereadCatalog();
      // A file mid-edit: the last good diagram stays, marked stale (design: Edge cases).
      if (u.stale && u.problem) {
        setStale(u.problem);
        say("Showing the last good diagram");
        return;
      }
      if (u.problem) {
        // The use case's function may have moved: the source change that led here has already asked for a check.
        setStatus({ text: `Not updated: ${u.problem}`, tone: "error" });
        return;
      }
      setStale(null);
      // A start drafted from the old analysis may name another function now: it is drafted again.
      setStarting(null);
      setPanel((p) => (p === "start" ? "inspector" : p));
      const n = ++redraws.current;
      // A newer save, a use case or project picked meanwhile, or a draw that took the canvas wins: this
      // redraw must not land over it (and save its boxes to the other use case).
      // The project by its open count: a rename replaces the project object and schedules no other redraw.
      const current = sameScreen(drawing, openedScreen(opens, shown), () => n === redraws.current);
      // Nothing is saved until the use case's own diagram is back (as while a use case is analyzed).
      setRedrawing(true);
      const d = dropPreview.current();
      if (d.dropped) keepLeftover({ open: d.open, sel: d.sel });
      try {
        const s = await backend.refresh(leftover.current?.open ?? latest.current.open);
        if (!current()) return;
        // A try or a preview on screen is not what the save changed: nothing pulses against it.
        const before = leftover.current ? null : latest.current.view;
        await show(s.view, s.open, undefined, true, current);
        if (!current()) return;
        // The selection from before a try, not the try's own: it is saved to the use case.
        const was = leftover.current?.sel;
        keepLeftover(null);
        if (was !== undefined) setSel(was);
        // What the save changed pulses, then fades (design: Live updates).
        if (before) pulse(changes(before, s.view));
        const t = latest.current.trace;
        const path = t ? await backend.datumPath(s.open, t.datum) : null;
        if (!current()) return;
        setTrace(t && path ? { datum: t.datum, path } : null);
        say(`Updated ${new Date().toLocaleTimeString()} · Tier ${u.tier} · ${u.millis} ms`);
      } catch (e) {
        if (!current()) return;
        // The try's or the preview's diagram is still on screen: clear it, so nothing of it is saved to the use case.
        if (leftover.current) {
          keepLeftover(null);
          clearCanvas();
        }
        fail(e);
      } finally {
        // The newest redraw lets saving go even when navigation overtook it.
        if (n === redraws.current) setRedrawing(false);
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
  }, [show, pulse, say, fail, rereadCatalog, clearCanvas, keepLeftover]);

  // The system view made again, where the camera is: Rust forgets it whenever the settings change.
  const systemRedraws = useRef(0);
  const redrawSystem = useCallback(async (): Promise<void> => {
    // Making the system view clears the use case on screen, so with one shown nothing starts, and
    // a run of it still on its way keeps the canvas, and so does a try on it.
    const current = claimSystem(drawing, () => shown.current.useCase === SYSTEM_CASE);
    if (current === null) return;
    // A use case picked meanwhile, or a newer draw, wins: this view is no longer the one on screen.
    const left = (): boolean => !current();
    const n = ++systemRedraws.current;
    // The system view takes the canvas back: a try on it goes, and none starts until it is drawn.
    const dropped = dropTry();
    if (dropped !== null) keepLeftover({ open: null, sel: dropped.sel });
    setRedrawingSystem(true);
    try {
      const s = await backend.systemView();
      if (left()) return;
      await show(s.view, s.open, undefined, true, current);
      if (left()) return;
      // The selection from before a try on the system view, not the try's own.
      const was = leftover.current?.sel;
      keepLeftover(null);
      if (was !== undefined) setSel(was);
      // A reload after a settings error clears it.
      say(systemStatus(s.view));
    } catch (e) {
      // A newer run or newer settings replaced it; their own redraw follows.
      if (isSuperseded(e) || left()) return;
      // A try's diagram is still on screen: clear it, so nothing of it is taken for the system view.
      if (leftover.current) {
        keepLeftover(null);
        clearCanvas();
      }
      fail(e);
    } finally {
      if (n === systemRedraws.current) setRedrawingSystem(false);
    }
  }, [show, say, fail, dropTry, clearCanvas, keepLeftover]);
  // Settings edited on disk: the use cases may differ. A use case still there follows in the
  // re-run's update; one removed or renamed gives way to its neighbour; with none shown, the first
  // one added runs; the system view is made again (design: Teaching Flowmap).
  useEffect(() => {
    const onProject = async (p: Opened): Promise<void> => {
      const { project: before, useCase: id } = shown.current;
      const next = id === SYSTEM_CASE ? id : (afterRemoving(before?.cases ?? [], p.cases, id) ?? "");
      // Kept now, not at the next render: another event may come first.
      shown.current = { project: p, useCase: next };
      setProject(p);
      rereadCatalog();
      rereadSuggestions();
      if (id === SYSTEM_CASE) {
        await redrawSystem();
        return;
      }
      if (next !== "") {
        if (mustRun(before?.cases ?? [], id, next)) void runCase(next);
        return;
      }
      if (id === "") return;
      // The canvas empties: a try on it goes too, so Back has nothing of the removed use case to restore.
      dropTry();
      keepLeftover(null);
      setUseCase("");
      setView(null);
      say("No use cases are left in .flowmap/use-cases.toml");
    };
    const off = backend.onProject((p) => {
      void onProject(p);
    });
    return (): void => {
      void off.then((f) => {
        f();
      });
    };
  }, [runCase, say, redrawSystem, rereadCatalog, rereadSuggestions, dropTry, keepLeftover]);

  /** Opens or closes a box: the one way every view (canvas, Enter, Outline) does it. */
  const { tried, toggle: toggleTried, owns: tryOwns } = trying;
  const toggleBox = useCallback(
    async (id: string, opening: boolean) => {
      // A suggestion being tried opens its boxes in its own diagram, not the use case's.
      if (tried !== null) {
        try {
          await toggleTried(id, opening);
        } catch (e) {
          fail(e);
        }
        return;
      }
      // A try on its way holds the canvas already: the saved use case's boxes wait for Back.
      if (tryOwns()) return;
      // A preview is a picture of what an entry would do: its boxes do not open.
      if (teach.previewing) return;
      // In the system view a use case opens as its own diagram.
      if (id.startsWith(CASE_PREFIX)) {
        if (opening) void runCase(id.slice(CASE_PREFIX.length));
        return;
      }
      // Taken before the backend is asked: a try, draw, project or use case (the last one removed) that took the
      // screen meanwhile wins, so this layout must not land over it.
      const screen = sameScreen(drawing, openedScreen(opens, shown), () => true);
      try {
        const s = await backend.toggle(open, id, opening);
        const ours = (): boolean => screen() && !tryOwns();
        await show(s.view, s.open, opening ? id : undefined, false, ours);
        if (ours()) setSel({ kind: "box", id });
      } catch (e) {
        fail(e);
      }
    },
    [open, show, runCase, fail, teach.previewing, tried, toggleTried, tryOwns],
  );

  const pickDatum = useCallback(
    async (d: string) => {
      // Labels in the system view are each use case's own: there is no one path to trace.
      if (inSystem) return;
      if (trace?.datum === d) {
        setTrace(null);
        return;
      }
      // A try, use case or project drawn meanwhile is not the analysis this path was traced in.
      const drawn = peek(drawing);
      try {
        const path = await backend.datumPath(open, d);
        if (!drawn() || tryOwns()) return;
        setTrace({ datum: d, path });
      } catch (e) {
        fail(e);
      }
    },
    [open, trace, inSystem, fail, tryOwns],
  );

  const rename = useCallback(
    async (datum: string, name: string) => {
      // A preview is not the analysis: a rename would redraw the real diagram under it.
      if (teach.previewing) return "Go back from the preview to rename.";
      // Nor is a tried suggestion: the rename would draw the saved use case over it.
      if (trying.tried !== null || tryOwns()) return "Go back from the try to rename.";
      try {
        const r = await backend.rename(open, datum, name);
        // A try started meanwhile took the canvas: the renamed use case waits for Back.
        const ours = (): boolean => !tryOwns();
        await show(r.shown.view, r.shown.open, undefined, true, ours);
        const label = r.label ?? datum;
        const path = await backend.datumPath(r.shown.open, label);
        if (ours()) setTrace({ datum: label, path });
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [open, show, teach.previewing, trying.tried, tryOwns],
  );

  const boxOf = useMemo(() => new Map((view?.boxes ?? []).map((b) => [b.id, b])), [view]);
  // Picked in another use case, or no longer on screen (a box closed over them): not picked here.
  const pickedIds = useMemo(() => (picked.useCase === useCase ? picked.ids.filter((id) => boxOf.has(id)) : []), [picked, useCase, boxOf]);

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
      // A tried suggestion is not the analysis Rust searches and reveals in, and a preview is not
      // the analysis either: a hit would reveal the real diagram under it.
      if (trying.tried !== null || teach.previewing) return;
      try {
        if (inSystem) {
          setSel({ kind: "box", id: h.box });
          frameNow(h.box);
          return;
        }
        // A try, use case or project drawn meanwhile took the canvas: this layout must not land over it.
        const drawn = peek(drawing);
        const project0 = shown.current.project;
        const ours = (): boolean => drawn() && shown.current.project === project0 && !tryOwns();
        const s = await backend.reveal(open, h.box);
        await show(s.view, s.open, h.box, false, ours);
        if (!ours()) return;
        setSel({ kind: "box", id: h.box });
        if (!h.datum) return;
        const path = await backend.datumPath(s.open, h.datum);
        if (ours()) setTrace({ datum: h.datum, path });
      } catch (e) {
        fail(e);
      }
    },
    [inSystem, open, show, frameNow, fail, trying.tried, teach.previewing, tryOwns],
  );

  const marks = marksUnknown({ previewing: teach.previewing, tried: trying.tried });
  const ui: Ui = useMemo(() => {
    const at = new Map((view?.names ?? []).map((n) => [n.datum, n.at]));
    // A try covers the analysis too: a trace from it does not show over the try.
    const onScreen = shownTrace(trace, teach.previewing || trying.tried !== null);
    return {
      ...boxFacts(view),
      trace: onScreen,
      canTrace: !inSystem && !teach.previewing && trying.tried === null,
      mark: (d) => markOf(onScreen, d),
      pickDatum,
      toggle: toggleBox,
      madeAt: (d) => at.get(d) ?? null,
      changed,
      rename,
      selectedBox: sel?.kind === "box" ? sel.id : null,
      pickedBoxes: new Set(pickedIds),
      selectedExchange: sel?.kind === "exchange" ? sel.id : null,
      since: teach.since ?? comparing.since,
      open,
      // A preview shows what an entry would change; the marks are for the diagram as analyzed.
      // A tried suggestion is not that diagram either: its boxes would wear the use case's marks.
      unknownOf: marks ? unknownOf(teach.unknown, view) : new Map(),
    };
  }, [
    view,
    trace,
    inSystem,
    pickDatum,
    toggleBox,
    changed,
    rename,
    sel,
    comparing.since,
    open,
    teach.previewing,
    teach.since,
    teach.unknown,
    trying.tried,
    marks,
    pickedIds,
  ]);

  // The view on screen, as Markdown with Mermaid, an SVG of this layout, or JSON.
  const exportAs = async (format: ExportFormat): Promise<void> => {
    if (!view || trying.tried !== null) return;
    const boxes = [...absolute(view, placed).values()];
    const lines = linksOf(view).map((l) => {
      const r = routes.get(l.key);
      return { exchanges: l.exchanges.map((x) => x.id), points: [...(r?.points ?? [])], card: r?.card ?? null };
    });
    try {
      const name = await backend.exportView(format, open, boxes, lines);
      if (name) say(`Exported ${name}`);
    } catch (e) {
      fail(e);
    }
  };

  // Named, so a use case can find it by name (`.flowmap/use-cases.toml`, site `App.tsx:openFolder`).
  const openFolder = (): void => {
    backend.openProject().then(opened, fail);
  };

  const { back: backFromPreview } = teach;
  const findUseCases = useCallback(async () => {
    // Another use case or project taken meanwhile wins: its diagram and panel are not drawn over.
    // A peek, not a claim: a run in flight is not cancelled by opening the panel.
    // Another folder, not a settings change, is another project.
    const drawn = peek(drawing);
    const opened0 = opens.current;
    const still = (): boolean => drawn() && opens.current === opened0;
    // A preview gives way first, one still being drawn too: a tried suggestion's boxes must open.
    await backFromPreview(still);
    if (!still()) return;
    openPanel("suggest");
    // Once the panel is open, the suggestions are the project's: another use case drawn meanwhile keeps them.
    // A read overtaken by a newer one, or from before another folder opened, is dropped.
    try {
      await findSuggestions(false);
    } catch (e) {
      setPanel("inspector");
      fail(e);
    }
  }, [fail, openPanel, backFromPreview, findSuggestions]);
  const addUseCases = useCallback(
    async (ids: string[]) => {
      try {
        const p = await backend.addUseCases(ids);
        setPanel("inspector");
        setProject(p);
        say(p.problem ?? (ids.length > 1 ? `Added ${String(ids.length)} use cases` : ""));
        const first = ids.at(0);
        // runCase lets a try go (and clears its diagram if the run fails); with no run, the diagram from before comes back.
        if (first !== undefined && p.cases.some((c) => c.id === first)) void runCase(first);
        else void tryBack().catch(fail);
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [runCase, say, tryBack, fail],
  );
  const ranking = useRanking(backend, suggested, panel === "suggest" && side.panel.shown);
  const backToInspector = (): void => {
    // Unconditionally: a try still on its way must not land after the panel closed.
    void trying.back();
    setPanel("inspector");
  };

  const showCatalog = useCallback((): void => {
    openPanel("catalog");
    readCatalog();
  }, [openPanel, readCatalog]);
  // Out of the Teach panel: an edited entry goes back to the catalog, which skipped its re-reads
  // while the entry was open and so is read again; a taught call goes back to Diagnostics.
  const leaveTeaching = (edited: boolean): void => {
    if (edited) showCatalog();
    else setPanel("diagnostics");
  };
  const removeEntry = useCallback(
    async (row: CatalogRow): Promise<string | null> => {
      try {
        await backend.removeEntry(row.kind, row.index, row.text);
        say(`Removed ${row.module} ${row.function} from .flowmap/catalog.toml`);
        readCatalog();
        // Re-running the use case on screen does not draw the system view: it is made again here.
        if (inSystem) void redrawSystem();
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [readCatalog, say, inSystem, redrawSystem],
  );
  // After a use case is added, renamed or removed: a system view switched to meanwhile may have
  // been made from the cases before the edit.
  const redrawIfSystem = useCallback((): void => {
    if (shown.current.useCase === SYSTEM_CASE) void redrawSystem();
  }, [redrawSystem]);
  const shownStart = draftFor(starting, useCase);
  // A try on its way owns the canvas before it is drawn (`tried` is set only then): a start
  // would draft from the saved use case's analysis under the try's diagram.
  const canStartHere = canStartOn({
    view,
    inSystem,
    // Back's redraw on its way still shows the preview's boxes, which the analysis does not have.
    previewing: teach.previewing || teach.restoring,
    tried: trying.tried !== null || trying.owns(),
    busy,
    redrawing,
    leftover: holdingLeftover,
  });
  const startHere = useCallback(
    async (from: StartFrom): Promise<void> => {
      if (trying.owns()) return;
      setStarting({ from, useCase, draft: null, problem: null });
      openPanel("start");
      const mine = (s: Starting | null): s is Starting => s?.from === from;
      try {
        const draft = await backend.draftUseCase(from);
        setStarting((s) => (mine(s) ? { ...s, draft } : s));
      } catch (e) {
        setStarting((s) => (mine(s) ? { ...s, problem: String(e) } : s));
      }
    },
    [openPanel, useCase, trying.owns],
  );
  // Groups made in the app (design: Groups): the panel reads its draft from the analysis on screen.
  const shownGrouping = grouping?.useCase === useCase ? grouping : null;
  const openGroup = useCallback(
    async (parent: string, group: string | null, ticked: readonly string[]): Promise<void> => {
      const mine: Grouping = { useCase, ticked, draft: null, problem: null };
      setGrouping(mine);
      openPanel("group");
      try {
        const draft = await backend.groupDraft(parent, group);
        setGrouping((g) => (g === mine ? { ...mine, draft } : g));
      } catch (e) {
        setGrouping((g) => (g === mine ? { ...mine, problem: String(e) } : g));
      }
    },
    [openPanel, useCase],
  );
  const saveGroup = useCallback(
    async (edit: GroupEdit): Promise<string | null> => {
      try {
        await backend.saveGroup(edit);
      } catch (e) {
        return String(e);
      }
      setPicked(NONE_PICKED);
      setGrouping(null);
      setPanel("inspector");
      say(`Saved ${edit.name} to .flowmap/groups.toml`);
      return null;
    },
    [say],
  );
  const removeGroup = useCallback(
    async (group: string): Promise<string | null> => {
      try {
        await backend.removeGroup(group);
      } catch (e) {
        return String(e);
      }
      setSel(null);
      say("Removed the group from .flowmap/groups.toml");
      return null;
    },
    [say],
  );
  const pickBox = (id: string): void => {
    const ids = pickToggle(pickedIds, id, boxOf);
    if (ids === pickedIds) return;
    setPicked({ useCase, ids });
    say(ids.length === 0 ? "Nothing picked" : `${ids.length} picked for a group: Group them from the inspector`);
  };
  const addStarted = useCallback(
    async (from: StartFrom, expect: Draft, title: string, actor: string): Promise<string | null> => {
      if (trying.owns()) return "A preview holds the canvas: go Back first.";
      // Another project opened meanwhile changes nothing here; another use case picked keeps the canvas.
      const [n, p0] = [runs.current, opens.current];
      try {
        const r = await backend.startUseCase(from, expect, title, actor);
        if (opens.current !== p0) return null;
        setProject(r.opened);
        redrawIfSystem();
        say(`Added ${title} to .flowmap/use-cases.toml`);
        if (runs.current !== n) return null;
        setStarting(null);
        setPanel("inspector");
        void runCase(r.id);
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [runCase, say, trying.owns, redrawIfSystem],
  );
  const renameCase = useCallback(
    async (title: string): Promise<string | null> => {
      // Another project opened meanwhile changes nothing here.
      const p0 = opens.current;
      try {
        const p = await backend.renameUseCase(useCase, title);
        if (opens.current !== p0) return null;
        setProject(p);
        redrawIfSystem();
        say(`Renamed to ${title}`);
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [useCase, say, redrawIfSystem],
  );
  const removeCase = useCallback(
    async (id: string): Promise<string | null> => {
      // Another project opened meanwhile changes nothing here, not even while a try gives way: `id`
      // is this one's. Another use case picked keeps the canvas.
      const [n, p0] = [runs.current, opens.current];
      try {
        // A try on screen goes first (a repair may be of the use case removed): Back would otherwise
        // draw it. Superseded (a newer try or a switch took the canvas meanwhile): nothing is removed.
        if (!(await trying.back())) return null;
        // A preview's diagram still being put back (the Teach panel closed for this one) lands before the removal.
        await teach.back().catch(() => undefined);
        if (opens.current !== p0) return null;
        const before = project?.cases ?? [];
        const p = await backend.removeUseCase(id);
        if (opens.current !== p0) return null;
        setProject(p);
        // Switched to the system view meanwhile: it may have been made from the cases before this edit.
        // Not with one use case left: the picker no longer offers the system view, and that one is shown instead.
        const redrawn = shown.current.useCase === SYSTEM_CASE && p.cases.length > 1;
        if (redrawn) void redrawSystem();
        setPanel("inspector");
        say("Removed from .flowmap/use-cases.toml");
        // A newer run took the canvas meanwhile: it stays, unless it is a system view the picker no longer offers.
        const next =
          runs.current === n
            ? afterRemove(before, p.cases, useCase, inSystem)
            : afterRemoveSuperseded(p.cases, shown.current.useCase === SYSTEM_CASE);
        if (next === null) return null;
        if (next.kind === "system") {
          if (!redrawn) void redrawSystem();
        } else if (next.kind === "run") void runCase(next.id);
        else if (next.kind === "none") {
          // A box toggle or redraw still on its way must not draw the removed use case back.
          shown.current = { ...shown.current, useCase: "" };
          claim(drawing);
          setUseCase("");
          setView(null);
        }
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [project, useCase, inSystem, runCase, redrawSystem, say, trying.back, teach.back],
  );

  // Upkeep (design: Teaching Flowmap): every use case is checked when the project is read and after
  // each save, a lookup in Rust; broken ones are marked and repaired with a preview.
  const [health, setHealth] = useState<readonly Health[]>([]);
  // Only the newest check's answer is taken: an older one may end after another project opened.
  const checks = useRef(newestOnly<readonly Health[]>());
  // Read when a check ends, not when `recheck` was made.
  const tryingNow = useRef(trying);
  tryingNow.current = trying;
  const recheck = useCallback((): void => {
    checks.current.ask(
      () => backend.checkUseCases(),
      (found) => {
        setHealth(found);
        // Rust lets go of a repair the check no longer offers: its preview goes too.
        if (staleRepair(tryingNow.current.tried, found)) void tryingNow.current.back().catch(() => undefined);
      },
      () => {
        setHealth([]);
      },
    );
  }, []);
  useEffect(() => {
    if (project && project.cases.length > 0) recheck();
    else {
      checks.current.drop();
      setHealth([]);
    }
  }, [project, recheck]);
  const recheckSoon = useRef(recheck);
  recheckSoon.current = recheck;
  // The repair being started, until its try is shown or given up.
  const repairStarting = useRef<string | null>(null);
  // A saved source can move any use case's code, whatever is on screen (the System view
  // re-analyzes nothing): the check runs again, and a repair preview ends, as its code may be stale.
  useEffect(() => {
    const off = backend.onSources(() => {
      if (endsOnSave(tryingNow.current.tried, repairStarting.current)) void tryingNow.current.back().catch(() => undefined);
      recheckSoon.current();
    });
    return (): void => {
      void off.then((f) => {
        f();
      });
    };
  }, []);
  const [pointing, setPointing] = useState<string | null>(null);
  // A pick begun in another project is not this one's to point.
  useEffect(() => {
    setPointing(null);
  }, [projectKey]);
  const titleOf = useCallback((id: string): string => project?.cases.find((c) => c.id === id)?.title ?? id, [project]);
  const repoint = useCallback(
    async (id: string, to: Repoint): Promise<string | null> => {
      // Another project opened meanwhile changes nothing here; another use case picked keeps the canvas.
      const mine = begun({ runs, projects: opens });
      try {
        const p = await backend.repointUseCase(id, to);
        if (!mine.project()) return null;
        // The diagram from before a repair's preview comes back first: a key site of another use
        // case runs nothing, and the preview must not stay on screen. The re-point is saved by
        // now, so a diagram that fails to come back does not undo what the project shows. Back runs only while
        // this re-point owns the canvas: another use case run meanwhile may have started its own preview.
        const owned = await restoreIfOwned(mine, trying.back);
        if (!mine.project()) return null;
        setPointing(null);
        setProject(p);
        say(to.kind === "key" ? `${titleOf(id)} now starts by its key` : `Re-pointed ${titleOf(id)}`);
        if (!owned) return null;
        if (rerunsAfterRepoint(to, id, useCase)) {
          setPanel("inspector");
          void runCase(id);
        }
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [trying.back, say, titleOf, useCase, runCase],
  );
  const healthBar = useMemo(() => {
    const label = attention(health);
    return label === null
      ? null
      : {
          broken: new Set(broken(health).map((h) => h.id)),
          label,
          onOpen: (): void => {
            openPanel("repair");
          },
        };
  }, [health, openPanel]);
  const shownCase = project?.cases.find((c) => c.id === useCase);

  // Teaching a call, from Diagnostics or the catalog: a try gives way first, since a preview analyzes
  // the use case, not the tried suggestion, and the two must not share the canvas.
  // Back also lets go of a try still on its way, which would otherwise land under the preview.
  const startTeaching = async (call: UnknownCall, row?: CatalogRow): Promise<void> => {
    try {
      // Superseded: a use case or project switch took the canvas, and teaching was reset for it.
      if (!(await trying.back())) return;
    } catch (e) {
      fail(e);
      return;
    }
    teach.start(call, row);
    openPanel("teach");
  };
  // Diagnostics is on screen only while the side panel is: the toolbar's pressed state says so.
  const diagnosticsShown = panel === "diagnostics" && side.panel.shown;

  return (
    <UiContext.Provider value={ui}>
      <TopBar
        project={project}
        useCase={useCase}
        busy={busy}
        onPickCase={(id) => void runCase(id)}
        search={view && trying.tried === null && !teach.previewing ? { find, kindOf, onJump: (h) => void jump(h) } : null}
        mode={view ? mode : null}
        onMode={setMode}
        comparing={view && !inSystem && trying.tried === null ? comparing : null}
        diagnostics={diag ? { shown: diagnosticsShown, gaps: view?.gaps.length ?? 0 } : null}
        onDiagnostics={() => {
          openPanel(diagnosticsShown ? "inspector" : "diagnostics");
        }}
        sideShown={side.panel.shown}
        onSide={side.toggleShown}
        canExport={view !== null && !inSystem && !teach.previewing && trying.tried === null}
        onExport={(f) => void exportAs(f)}
        onFindUseCases={() => void findUseCases()}
        onCatalog={showCatalog}
        onOpenFolder={openFolder}
        onUseCase={() => {
          openPanel("usecase");
        }}
        health={healthBar}
        updates={updateItems}
      />
      <main>
        <div
          className="stage"
          ref={camera.stageRef}
          tabIndex={-1}
          onKeyDown={(e) => {
            if (e.key === "Enter" && sel?.kind === "box" && !keepsItsKeys(e.target)) {
              const b = boxOf.get(sel.id);
              if (b && b.children > 0) void toggleBox(b.id, !b.open);
            }
            if (e.key === "Escape") setTrace(null);
          }}
        >
          {view && mode === "outline" ? (
            <Outline view={view} sel={sel} boxOf={boxOf} onSelect={setSel} onToggle={(id, o) => void toggleBox(id, o)} />
          ) : view ? (
            <Canvas
              view={view}
              scope={useCase}
              placed={placed}
              routes={routes}
              onSelect={selectOrClear}
              onPick={canStartHere ? pickBox : undefined}
              onMoveEnd={saveSoon}
            />
          ) : (
            <EmptyState
              opened={project !== null}
              problem={project?.problem ?? null}
              busy={busy}
              onFindUseCases={() => void findUseCases()}
              onOpenFolder={openFolder}
            />
          )}
          <UpdateBanner updates={updates} />
          <StatusStrip
            status={status}
            stale={stale}
            onStale={() => {
              openPanel("diagnostics");
            }}
          />
        </div>
        {side.panel.shown && (
          <SidePanel width={side.panel.width} onWidth={side.setWidth}>
            {panel === "suggest" ? (
              <SuggestionsPanel
                found={suggested}
                ranks={ranking.ranks}
                progress={ranking.progress}
                tried={trying.tried}
                busy={busy || redrawing || redrawingSystem}
                onTry={async (id) => {
                  // The use case being analyzed or redrawn would take the canvas from under the try.
                  if (busy || redrawing || redrawingSystem) return "Wait for the analysis to finish.";
                  const e = await trying.start(id);
                  if (!e) {
                    // A start drafted from the saved use case no longer matches the canvas.
                    setStarting(null);
                    say("Preview, not saved");
                  }
                  return e;
                }}
                onBack={() => {
                  void trying.back();
                  say("");
                }}
                onAdd={addUseCases}
                onOpen={(id) => {
                  // runCase lets the try go, and clears its diagram if the run fails.
                  setPanel("inspector");
                  void runCase(id);
                }}
                onClose={backToInspector}
              />
            ) : panel === "catalog" ? (
              <CatalogPanel
                list={catalog}
                onEdit={(row) => {
                  if (!row.teach) return;
                  void startTeaching(callOf(row), row);
                }}
                onRemove={removeEntry}
                onClose={backToInspector}
              />
            ) : panel === "diagnostics" && diag ? (
              <DiagnosticsPanel
                diag={diag}
                view={view}
                stale={stale}
                unknown={marks ? teach.unknown : null}
                groups={groupProblems}
                onTeach={(c) => {
                  void startTeaching(c);
                }}
                onStart={canStartHere ? (f): void => void startHere(f) : undefined}
                onClose={backToInspector}
              />
            ) : panel === "group" && shownGrouping ? (
              <GroupPanel
                key={`${shownGrouping.draft?.parent ?? ""} ${shownGrouping.draft?.group?.id ?? ""}`}
                draft={shownGrouping.draft}
                problem={shownGrouping.problem}
                picked={shownGrouping.ticked}
                onSave={saveGroup}
                onClose={backToInspector}
              />
            ) : panel === "start" && shownStart ? (
              <StartPanel
                key={JSON.stringify(shownStart.from)}
                draft={shownStart.draft}
                problem={shownStart.problem}
                actors={actorChoices(view)}
                onStart={(title, actor) =>
                  shownStart.draft ? addStarted(shownStart.from, shownStart.draft, title, actor) : Promise.resolve("nothing is drafted yet")
                }
                onClose={() => {
                  setStarting(null);
                  setPanel("inspector");
                }}
              />
            ) : panel === "usecase" && shownCase ? (
              <UseCasePanel
                key={shownCase.id}
                summary={shownCase}
                onRename={renameCase}
                onRemove={() => removeCase(shownCase.id)}
                onClose={backToInspector}
              />
            ) : panel === "repair" ? (
              <RepairPanel
                broken={broken(health)}
                offers={keyOffers(health)}
                titleOf={titleOf}
                tried={trying.tried !== null && isRepairKey(trying.tried) ? trying.tried : null}
                busy={busy || redrawing || redrawingSystem}
                onTry={async (id, to) => {
                  // As a suggestion's try: the analysis would take the canvas from under the preview.
                  if (busy || redrawing || redrawingSystem) return "Wait for the analysis to finish.";
                  const key = repairKey(id, to);
                  repairStarting.current = key;
                  try {
                    const e = await trying.start(key);
                    if (!e) say("Preview, not saved");
                    return e;
                  } finally {
                    if (repairStarting.current === key) repairStarting.current = null;
                  }
                }}
                onBack={() => {
                  void trying.back();
                  say("");
                }}
                onRepoint={repoint}
                onRemove={removeCase}
                onPick={(id) => {
                  // The diagram from before a preview comes back first, so search and "Point … here" show;
                  // not once another project opened, another use case ran or another preview started meanwhile.
                  const mine = begun({ runs, projects: opens });
                  void restoreIfOwned(mine, trying.back).then((owned) => {
                    if (!owned) return;
                    setPointing(id);
                    setPanel("inspector");
                    say(`Find the function with search, then choose Point ${titleOf(id)} here`);
                  });
                }}
                onDecline={async (id) => {
                  // Another project opened meanwhile has its own use cases, maybe of the same id.
                  const mine = begun({ runs, projects: opens });
                  try {
                    await backend.declineKeySite(id);
                    if (!mine.project()) return null;
                    setHealth((all) => all.map((h) => (h.id === id ? { ...h, key_site: null } : h)));
                    // A check begun before the choice was saved may still offer it: a newer one supersedes it.
                    recheck();
                    return null;
                  } catch (e) {
                    return String(e);
                  }
                }}
                onClose={backToInspector}
              />
            ) : panel === "teach" && teach.teaching ? (
              <TeachPanel
                key={`${teach.teaching.site} ${teach.teaching.callee} ${teach.editing ? "edit" : "teach"}`}
                call={teach.teaching}
                initial={teach.editing?.teach ? formOf(teach.editing.teach) : undefined}
                editing={teach.editing !== null}
                actors={actorsOf(view)}
                previewing={teach.previewing}
                toToml={(e) => backend.entryToml(e, teach.teaching?.site ?? "")}
                reach={backend.keyReach}
                onPreview={async (toml) => {
                  const p = await teach.preview(toml);
                  if (p && typeof p !== "string") say("Preview, not saved");
                  return p;
                }}
                onSave={async (toml) => {
                  const edited = teach.editing !== null;
                  const e = await teach.save(toml);
                  if (typeof e === "string") return e;
                  say("Saved to .flowmap/catalog.toml");
                  if (inSystem) void redrawSystem();
                  // A save superseded by another call taught leaves that call's panel where it is.
                  if (e.current) leaveTeaching(edited);
                  return null;
                }}
                onBack={() => {
                  void teach.back();
                  say("");
                }}
                onClose={() => {
                  const edited = teach.editing !== null;
                  void teach.stop();
                  leaveTeaching(edited);
                }}
              />
            ) : view ? (
              <Inspector
                view={view}
                sel={sel}
                boxOf={boxOf}
                onSelect={setSel}
                onStart={canStartHere ? (id): void => void startHere({ kind: "box", id }) : undefined}
                pointing={
                  pointing !== null && canStartHere
                    ? {
                        title: titleOf(pointing),
                        point: (id): void => {
                          void repoint(pointing, { kind: "box", id }).then((e) => {
                            if (e !== null) setStatus({ text: e, tone: "error" });
                          });
                        },
                      }
                    : undefined
                }
                groups={
                  canStartHere
                    ? {
                        picked: pickedIds,
                        onGroup: (parent, group, ticked): void => void openGroup(parent, group, ticked),
                        onRemove: removeGroup,
                        onClearPicked: (): void => {
                          setPicked(NONE_PICKED);
                        },
                      }
                    : undefined
                }
              />
            ) : (
              <aside />
            )}
          </SidePanel>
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
