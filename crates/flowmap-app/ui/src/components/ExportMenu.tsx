import { Menu } from "./Menu";

export type ExportFormat = "mermaid" | "svg" | "json";

const FORMATS: readonly (readonly [ExportFormat, string])[] = [
  ["mermaid", "Mermaid (Markdown)"],
  ["svg", "SVG image"],
  ["json", "JSON"],
];

/** Export as a menu button: a format is chosen only by Enter, Space or a click (see Menu). */
export function ExportMenu({ onExport }: { onExport: (format: ExportFormat) => void }): React.JSX.Element {
  return <Menu label="Export" menuLabel="Export as" items={FORMATS} onPick={onExport} />;
}
