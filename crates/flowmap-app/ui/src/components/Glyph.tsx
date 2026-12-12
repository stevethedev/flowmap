import type { Glyph as GlyphName } from "../model/glyphs";

/** Each glyph on a 16-unit grid, drawn with the current colour's 1.5-unit stroke. Constant markup only. */
const PATHS: Readonly<Record<GlyphName, React.JSX.Element>> = {
  person: (
    <>
      <circle cx="8" cy="5" r="2.75" />
      <path d="M2.75 14c0-3 2.35-4.75 5.25-4.75S13.25 11 13.25 14" />
    </>
  ),
  window: (
    <>
      <rect x="2" y="2.75" width="12" height="10.5" rx="1.5" />
      <path d="M2 6h12M7 6v7.25" />
    </>
  ),
  browser: (
    <>
      <rect x="2" y="2.75" width="12" height="10.5" rx="1.5" />
      <path d="M2 6h12M4.25 4.4h.01M6 4.4h.01" />
    </>
  ),
  rack: (
    <>
      <rect x="2.75" y="2" width="10.5" height="5" rx="1" />
      <rect x="2.75" y="9" width="10.5" height="5" rx="1" />
      <path d="M5 4.5h.01M5 11.5h.01" />
    </>
  ),
  cylinder: (
    <>
      <ellipse cx="8" cy="4" rx="5" ry="2" />
      <path d="M3 4v8c0 1.1 2.25 2 5 2s5-.9 5-2V4M3 8c0 1.1 2.25 2 5 2s5-.9 5-2" />
    </>
  ),
  bars: (
    <>
      <rect x="3" y="2.5" width="10" height="2.5" rx="0.75" />
      <rect x="3" y="6.75" width="10" height="2.5" rx="0.75" />
      <rect x="3" y="11" width="10" height="2.5" rx="0.75" />
    </>
  ),
  cloud: <path d="M4.75 10.5h6.5a2.75 2.75 0 0 0 .2-5.5 3.75 3.75 0 0 0-7.2 1A2.25 2.25 0 0 0 4.75 10.5ZM8 10.5v2.75M6.25 14h3.5" />,
  folder: <path d="M2 4.25h4.25L7.75 6H14v7.25H2Z" />,
  file: <path d="M4 2h5l3 3v9H4ZM9 2v3h3" />,
  drawer: (
    <>
      <rect x="2.5" y="2.75" width="11" height="10.5" rx="1" />
      <path d="M2.5 8h11M6.5 5.4h3M6.5 10.6h3" />
    </>
  ),
};

/** A box's glyph. Hidden from screen readers: the box says its kind in words. */
export function Glyph({ name }: { name: GlyphName }): React.JSX.Element {
  return (
    <svg className="glyph" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
      {PATHS[name]}
    </svg>
  );
}
