import { useEffect, useState } from "react";
import { backend } from "../../backend";
import { provenanceLine } from "../../model/catalog";
import type { CodeTarget, Provenance } from "../../types";
import { useUi } from "../../ui";

/** The catalog entries behind a box or a line (design: Teaching Flowmap), each with where it applied first. */
export function FromCatalog({ target }: { target: CodeTarget }): React.JSX.Element | null {
  const ui = useUi();
  const [found, setFound] = useState<Provenance[]>([]);
  const key = JSON.stringify(target);
  useEffect(() => {
    let live = true;
    setFound([]);
    backend.provenance(target, ui.open).then(
      (p) => {
        if (live) setFound(p);
      },
      () => {
        if (live) setFound([]);
      },
    );
    return (): void => {
      live = false;
    };
    // `key` stands for `target`, which is a new object on every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, ui.open]);
  if (found.length === 0) return null;
  return (
    <section className="code">
      <h3>From catalog</h3>
      <ul className="from-catalog">
        {found.map((p) => (
          <li key={`${p.hit.kind} ${p.hit.module} ${p.hit.function}`} title={`Applied at ${p.hit.site}`}>
            {provenanceLine(p)}
          </li>
        ))}
      </ul>
    </section>
  );
}
