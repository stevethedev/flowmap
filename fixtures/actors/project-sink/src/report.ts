import { saveFile } from "./download";
import { render } from "./render";

export function onDownload() {
  const report = render();
  saveFile("report.csv", report);
}
