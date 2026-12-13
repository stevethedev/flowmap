/** At this size in pixels and below, the heavier drawing: the large one's strokes close up. */
const SMALL_MAX = 32;

/**
 * The two drawings of the mark, as in crates/flowmap-app/icons/source but without the icon's tile, each viewBox
 * cropped to the drawing so `size` is the mark's own height.
 */
const DRAWINGS = {
  large: { viewBox: "17 17 66 66", route: "M32 55V23h36M32 42h24", width: 11, dot: { cy: 74, r: 9 } },
  small: { viewBox: "16 16 69 69", route: "M32 52V24h35M32 43h22", width: 15, dot: { cy: 75, r: 9.5 } },
} as const;

/**
 * The Flowmap mark: an F routed from a datum, the F in the ink colour and the datum in the traced-datum blue, so it
 * follows the theme. Hidden from screen readers: the name beside it says it. Never animated: the dot means what a
 * traced datum means.
 */
export function Mark({ size, className }: { size: number; className: string }): React.JSX.Element {
  const drawing = DRAWINGS[size <= SMALL_MAX ? "small" : "large"];
  return (
    <svg className={`mark ${className}`} viewBox={drawing.viewBox} width={size} height={size} aria-hidden="true" focusable="false">
      <path className="mark-route" d={drawing.route} strokeWidth={drawing.width} />
      <circle className="mark-datum" cx="32" cy={drawing.dot.cy} r={drawing.dot.r} />
    </svg>
  );
}
