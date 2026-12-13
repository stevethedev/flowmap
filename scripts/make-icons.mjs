#!/usr/bin/env node
// Makes every app icon in crates/flowmap-app/icons from the SVG masters in icons/source, so the icons are never
// edited by hand. The mark is drawn twice: `large`, and `small` with heavier strokes for 32 px and below, where
// the large drawing's strokes close up. macOS gets Apple's padded tile (icon.icns); Windows and Linux get a tile
// that fills the square (icon.ico and the PNGs).
// Usage: node scripts/make-icons.mjs   (on macOS: iconutil makes icon.icns; the webview's packages must be installed)
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

/** At this many pixels (or points, on macOS) and below, the small drawing. */
const SMALL_MAX = 32;
export const drawingFor = (size) => (size <= SMALL_MAX ? "small" : "large");

/** The PNGs tauri.conf.json and the Windows bundle name, by file and pixel size. */
const PNGS = {
  "32x32.png": 32,
  "64x64.png": 64,
  "128x128.png": 128,
  "128x128@2x.png": 256,
  "icon.png": 512,
  "Square30x30Logo.png": 30,
  "Square44x44Logo.png": 44,
  "Square71x71Logo.png": 71,
  "Square89x89Logo.png": 89,
  "Square107x107Logo.png": 107,
  "Square142x142Logo.png": 142,
  "Square150x150Logo.png": 150,
  "Square284x284Logo.png": 284,
  "Square310x310Logo.png": 310,
  "StoreLogo.png": 50,
};

/** The images in icon.ico. */
const ICO_SIZES = [16, 24, 32, 48, 64, 256];

/** The images in icon.icns, by iconset name: its size in points (which picks the drawing) and in pixels. */
const ICNS = Object.fromEntries(
  [16, 32, 128, 256, 512].flatMap((points) => [
    [`icon_${points}x${points}.png`, { points, pixels: points }],
    [`icon_${points}x${points}@2x.png`, { points, pixels: points * 2 }],
  ]),
);

/** An .ico of PNG images, each `{ size, png }`, largest last as Windows prefers. A 256 px image is written as 0. */
export function ico(images) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(1, 2); // type 1: icon
  header.writeUInt16LE(images.length, 4);
  let offset = header.length + 16 * images.length;
  const entries = images.map(({ size, png }) => {
    const entry = Buffer.alloc(16);
    entry.writeUInt8(size >= 256 ? 0 : size, 0);
    entry.writeUInt8(size >= 256 ? 0 : size, 1);
    entry.writeUInt16LE(1, 4); // colour planes
    entry.writeUInt16LE(32, 6); // bits per pixel
    entry.writeUInt32LE(png.length, 8);
    entry.writeUInt32LE(offset, 12);
    offset += png.length;
    return entry;
  });
  return Buffer.concat([header, ...entries, ...images.map((image) => image.png)]);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = fileURLToPath(new URL("..", import.meta.url));
  const icons = join(root, "crates/flowmap-app/icons");
  const tauri = join(root, "crates/flowmap-app/ui/node_modules/@tauri-apps/cli/tauri.js");
  const work = mkdtempSync(join(tmpdir(), "flowmap-icons-"));
  try {
    /** Renders `tile-<drawing>.svg` or `macos-<drawing>.svg` at each size; returns the folder holding `<n>x<n>.png`. */
    const render = (tile, drawing, sizes) => {
      const out = join(work, `${tile}-${drawing}`);
      const svg = join(icons, "source", `${tile}-${drawing}.svg`);
      execFileSync("node", [tauri, "icon", svg, "-o", out, "-p", [...new Set(sizes)].join(",")], { stdio: "ignore" });
      return (size) => join(out, `${size}x${size}.png`);
    };
    const sizesOf = (all, drawing) => all.filter((size) => drawingFor(size) === drawing);
    const tileSizes = [...Object.values(PNGS), ...ICO_SIZES];
    const tile = {
      large: render("tile", "large", sizesOf(tileSizes, "large")),
      small: render("tile", "small", sizesOf(tileSizes, "small")),
    };

    for (const [file, size] of Object.entries(PNGS)) copyFileSync(tile[drawingFor(size)](size), join(icons, file));
    const images = ICO_SIZES.map((size) => ({ size, png: readFileSync(tile[drawingFor(size)](size)) }));
    writeFileSync(join(icons, "icon.ico"), ico(images));

    const icns = Object.values(ICNS);
    const pixelsFor = (drawing) => icns.filter((i) => drawingFor(i.points) === drawing).map((i) => i.pixels);
    const macos = { large: render("macos", "large", pixelsFor("large")), small: render("macos", "small", pixelsFor("small")) };
    const iconset = join(work, "icon.iconset");
    mkdirSync(iconset);
    for (const [name, { points, pixels }] of Object.entries(ICNS)) copyFileSync(macos[drawingFor(points)](pixels), join(iconset, name));
    execFileSync("iconutil", ["-c", "icns", iconset, "-o", join(icons, "icon.icns")]);
    console.log(`Wrote ${Object.keys(PNGS).length} PNGs, icon.ico and icon.icns in ${icons}.`);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}
