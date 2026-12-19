/** The toolbar's and the canvas's icons. */
export type IconName =
  | "more"
  | "diagnostics"
  | "minus"
  | "plus"
  | "fit"
  | "panel"
  | "when"
  | "export"
  | "folder"
  | "chevron"
  | "close"
  | "search"
  | "diagram"
  | "outline"
  | "attention";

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
  folder: (
    <path d="M2 4.25c0-.83.67-1.5 1.5-1.5h2.75l1.5 1.75h4.75c.83 0 1.5.67 1.5 1.5v5.75c0 .83-.67 1.5-1.5 1.5h-9c-.83 0-1.5-.67-1.5-1.5Z" />
  ),
  chevron: <path d="M5 6.5 8 9.5 11 6.5" />,
  close: <path d="M4.5 4.5 11.5 11.5M11.5 4.5 4.5 11.5" />,
  search: (
    <>
      <circle cx="7" cy="7" r="4.25" />
      <path d="M10.25 10.25 13.5 13.5" />
    </>
  ),
  diagram: (
    <>
      <rect x="1.75" y="2.5" width="5.5" height="4" rx="1" />
      <rect x="8.75" y="9.5" width="5.5" height="4" rx="1" />
      <path d="M4.5 6.5v5h4.25" />
    </>
  ),
  outline: <path d="M2.5 3.5h2M6.5 3.5h7M4.5 8h2M8.5 8h5M4.5 12.5h2M8.5 12.5h5" />,
  panel: (
    <>
      <rect x="2" y="2.75" width="12" height="10.5" rx="1.5" />
      <path d="M10 2.75v10.5" />
    </>
  ),
  attention: <path d="M8 2.25 14.25 13.25H1.75ZM8 6.5v3M8 11.25v.25" />,
};

/** An icon. Hidden from screen readers: its button carries the name. */
export function Icon({ name }: { name: IconName }): React.JSX.Element {
  return (
    <svg className="icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
      {PATHS[name]}
    </svg>
  );
}
