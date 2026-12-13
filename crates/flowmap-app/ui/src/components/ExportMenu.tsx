import { Icon } from "./Icon";
import { Menu } from "./Menu";

export type ExportFormat = "mermaid" | "svg" | "json";

export const FORMATS: readonly (readonly [ExportFormat, string])[] = [
  ["mermaid", "Mermaid (Markdown)"],
  ["svg", "SVG image"],
  ["json", "JSON"],
];

/**
 * Export as a menu button: a format is chosen only by Enter, Space or a click (see Menu). It shows
 * its word, or in a middling window its icon (bars.css), and is named Export either way; a narrow window
 * puts the formats in the More menu instead.
 */
export function ExportMenu({ onExport }: { onExport: (format: ExportFormat) => void }): React.JSX.Element {
  const label = (
    <>
      <Icon name="export" />
      <span className="act-words">Export</span>
    </>
  );
  return <Menu label={label} name="Export" menuLabel="Export as" items={FORMATS} onPick={onExport} />;
}
