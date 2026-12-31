import { fmtSet } from "../../model/text";
import { countsFunctions, crumbs } from "../../model/boxes";
import { glyphOf } from "../../model/glyphs";
import type { Selection } from "../../model/selection";
import type { Exchange, View, VisibleBox } from "../../types";
import { useUi } from "../../ui";
import { DataSet, NoteLine } from "../DataSet";
import { Glyph } from "../Glyph";
import { canStart } from "../../model/start";
import { groupable, pickedParent } from "../../model/groups";
import { useState } from "react";
import { CodePlaces } from "./CodePlaces";
import { FromCatalog } from "./FromCatalog";
import { RenameDatum } from "./RenameDatum";
import { SinceSummary } from "./SinceSummary";

/** A box's head: where it is, its glyph and name on a band of its kind's colour, and its kind. */
function BoxHead({
  box,
  path,
  onSelect,
}: {
  box: VisibleBox;
  /** The box's containers, outermost first. */
  path: readonly VisibleBox[];
  onSelect: (s: Selection) => void;
}): React.JSX.Element {
  const glyph = glyphOf(box);
  return (
    <header className={`panel-head pk-${box.kind}`}>
      {path.length > 0 && (
        <nav className="crumbs" aria-label="Inside">
          {path.map((c, i) => (
            <span key={c.id}>
              {i > 0 && <b aria-hidden="true"> › </b>}
              <button
                onClick={() => {
                  onSelect({ kind: "box", id: c.id });
                }}
              >
                {c.label}
              </button>
            </span>
          ))}
        </nav>
      )}
      <h2>
        {glyph && <Glyph name={glyph} />}
        {box.label}
      </h2>
      <p className="panel-kind">
        {box.kind}
        {countsFunctions(box.kind) ? ` · ${box.functions} functions` : ""}
      </p>
      {box.kind === "group" && (
        <p className="panel-note">
          {box.note && (
            <>
              {box.note}
              <br />
            </>
          )}
          <small>Named by you in .flowmap/groups.toml, not by the code.</small>
        </p>
      )}
    </header>
  );
}

/** What the Inspector offers for groups (design: Groups); absent where none can be made (the system view, a preview). */
export interface GroupActions {
  /** Boxes Shift- or Cmd-clicked on the canvas, siblings. */
  readonly picked: readonly string[];
  /** Opens the group panel for `parent`, editing `group` when named, with `ticked` ticked. */
  readonly onGroup: (parent: string, group: string | null, ticked: readonly string[]) => void;
  /** Takes the group out of groups.toml; null, or why not. */
  readonly onRemove: (group: string) => Promise<string | null>;
  readonly onClearPicked: () => void;
}

/** The boxes picked on the canvas, and Group… for them. */
function Picked({ groups, boxOf }: { groups: GroupActions; boxOf: Map<string, VisibleBox> }): React.JSX.Element | null {
  const parent = pickedParent(groups.picked, boxOf);
  if (parent === null) return null;
  const n = groups.picked.length;
  return (
    <section className="picked" aria-label="Picked boxes">
      <p className="kind">
        {n} {n === 1 ? "box" : "boxes"} picked: {groups.picked.map((id) => boxOf.get(id)?.label ?? id).join(", ")}
      </p>
      <div className="actions">
        <button
          className="act"
          onClick={() => {
            groups.onGroup(parent, null, groups.picked);
          }}
        >
          Group {n === 1 ? "it" : `these ${n}`}…
        </button>
        <button className="act ghost" onClick={groups.onClearPicked}>
          Clear
        </button>
      </div>
    </section>
  );
}

/** Edit and Remove for a group box; Remove asks once more. */
function GroupButtons({ box, groups }: { box: VisibleBox; groups: GroupActions }): React.JSX.Element {
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <>
      <button
        className="act ghost"
        onClick={() => {
          if (box.parent !== null) groups.onGroup(box.parent, box.id, []);
        }}
      >
        Edit group…
      </button>
      {confirming ? (
        <p className="confirm">
          Remove {box.label}? Its boxes stay, in {box.parent === "." ? "the system" : "their folder"}.{" "}
          <button
            className="act"
            onClick={() => {
              void groups.onRemove(box.id).then((e) => {
                setError(e);
                setConfirming(false);
              });
            }}
          >
            Remove
          </button>{" "}
          <button
            className="act ghost"
            onClick={() => {
              setConfirming(false);
            }}
          >
            Keep
          </button>
        </p>
      ) : (
        <button
          className="act ghost"
          onClick={() => {
            setConfirming(true);
          }}
        >
          Remove group
        </button>
      )}
      {error && (
        <p className="error confirm" role="alert">
          {error}
        </p>
      )}
    </>
  );
}

export function Inspector({
  view,
  sel,
  boxOf,
  onSelect,
  onStart,
  pointing,
  groups,
}: {
  view: View;
  sel: Selection;
  boxOf: Map<string, VisibleBox>;
  onSelect: (s: Selection) => void;
  /** Starts a use case at a function's box, where the view can (design: Teaching Flowmap). */
  onStart?: (id: string) => void;
  /** A broken use case being repaired by picking its function (design: Teaching Flowmap, Upkeep). */
  pointing?: { title: string; point: (id: string) => void } | undefined;
  groups?: GroupActions | undefined;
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
  const pickedBlock = groups && <Picked groups={groups} boxOf={boxOf} />;
  if (!sel) {
    return (
      <aside>
        {pickedBlock}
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
        <FromCatalog target={{ kind: "line", asker: x.asker, answerer: x.answerer }} />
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
      <BoxHead box={b} path={crumbs(b.id, boxOf).slice(0, -1)} onSelect={onSelect} />
      {pickedBlock}
      <p className="ev">{b.id}</p>
      <CodePlaces target={{ kind: "box", id: b.id }} />
      <FromCatalog target={{ kind: "box", id: b.id }} />
      <div className="actions">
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
        {onStart && canStart(b) && (
          <button
            className="act ghost"
            onClick={() => {
              onStart(b.id);
            }}
          >
            Start a use case here
          </button>
        )}
        {groups && groupable(b, boxOf) && b.parent !== null && !groups.picked.includes(b.id) && (
          <button
            className="act ghost"
            onClick={() => {
              if (b.parent !== null) groups.onGroup(b.parent, null, [b.id]);
            }}
          >
            Group with siblings…
          </button>
        )}
        {groups && b.kind === "group" && <GroupButtons key={b.id} box={b} groups={groups} />}
        {pointing && canStart(b) && (
          <button
            className="act"
            onClick={() => {
              pointing.point(b.id);
            }}
          >
            Point {pointing.title} here
          </button>
        )}
      </div>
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
