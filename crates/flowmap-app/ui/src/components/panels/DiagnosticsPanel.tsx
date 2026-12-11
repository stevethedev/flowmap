import type { Diagnostics, View } from "../../types";

/** What the run says about itself (design: Edge cases, "Trust"). */
export function DiagnosticsPanel({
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
