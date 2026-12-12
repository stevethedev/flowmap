/** The toolbar's and the canvas's icons. */
export type IconName = "more" | "diagnostics" | "minus" | "plus" | "fit" | "panel" | "when" | "export";

/** Each icon on a 16-unit grid, drawn with the current colour's 1.5-unit stroke. Constant markup only. */
const PATHS: Readonly<Record<IconName, React.JSX.Element>> = {
  more: (
    <g fill="currentColor" stroke="none">
      <circle cx="3.5" cy="8" r="1.25" />
      <circle cx="8" cy="8" r="1.25" />
      <circle cx="12.5" cy="8" r="1.25" />
    </g>
  ),
  diagnostics: <path d="M1.75 8.5h3l1.75-4.5 3 8 1.75-3.5h3" />,
  minus: <path d="M3.5 8h9" />,
  plus: <path d="M3.5 8h9M8 3.5v9" />,
  fit: <path d="M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10" />,
  when: <path d="M8 2.5 13.5 8 8 13.5 2.5 8Z" />,
  export: <path d="M8 2.5v7.5M5 7l3 3 3-3M2.75 10.5v2.75h10.5V10.5" />,
  panel: (
    <>
      <rect x="2" y="2.75" width="12" height="10.5" rx="1.5" />
      <path d="M10 2.75v10.5" />
    </>
  ),
};

/** An icon. Hidden from screen readers: its button carries the name. */
export function Icon({ name }: { name: IconName }): React.JSX.Element {
  return (
    <svg className="icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
      {PATHS[name]}
    </svg>
  );
}
