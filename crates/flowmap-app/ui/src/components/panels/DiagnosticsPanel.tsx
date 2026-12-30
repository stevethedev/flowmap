import { startsOf } from "../../model/start";
import { codeSpans } from "../../model/text";
import type { Diagnostics, GroupProblem, StartFrom, UnknownCall, View } from "../../types";

/** What the run says about itself (design: Edge cases, "Trust"). */
export function DiagnosticsPanel({
  diag,
  view,
  stale,
  unknown,
  groups = [],
  onTeach,
  onStart,
  onClose,
}: {
  diag: Diagnostics;
  view: View | null;
  stale: string | null;
  /** Calls out of the workspace no catalog entry covers, once read (design: Teaching Flowmap). */
  unknown: readonly UnknownCall[] | null;
  /** What no longer holds of the project's groups (spec: Rule 10.6). */
  groups?: readonly GroupProblem[];
  onTeach: (call: UnknownCall) => void;
  /** Starts a use case from a function a call is handed; unset while starting is off (a preview or a try is on screen). */
  onStart?: (from: StartFrom) => void;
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
      {groups.length > 0 && (
        <>
          <h3>Groups</h3>
          <ul>
            {groups.map((g) => (
              <li key={`${g.group} ${g.problem}`}>
                <strong>{g.group}</strong>:{" "}
                {codeSpans(g.problem).map((p, i) => (p.code ? <code key={i}>{p.text}</code> : <span key={i}>{p.text}</span>))}
              </li>
            ))}
          </ul>
        </>
      )}
      <h3>
        Calls Flowmap cannot see into <small>{unknown?.length ?? ""}</small>
      </h3>
      {unknown === null ? (
        <p className="ev">Reading…</p>
      ) : unknown.length === 0 ? (
        <p className="ev">None: every call out of the workspace is in the catalog.</p>
      ) : (
        <ul className="suggestions">
          {unknown.map((u) => {
            const key = u.keys.at(0);
            const name = key ? `${key.module} ${key.function}` : u.callee;
            return (
              <li key={`${u.site} ${name}`}>
                <div className="what">
                  <strong>{name}</strong>
                  <small>{u.site}</small>
                </div>
                <button
                  className="act small"
                  aria-label={`Teach ${name}`}
                  onClick={() => {
                    onTeach(u);
                  }}
                >
                  Teach
                </button>
                {onStart &&
                  startsOf(u).map((s) => (
                    <button
                      key={s.from.arg}
                      className="act ghost small"
                      aria-label={`${s.label}: ${name}`}
                      onClick={() => {
                        onStart(s.from);
                      }}
                    >
                      {s.label}
                    </button>
                  ))}
              </li>
            );
          })}
        </ul>
      )}
    </aside>
  );
}
