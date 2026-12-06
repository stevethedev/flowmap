import { pack } from "./pack";

export class Editor {
  state = { name: "untitled", zoom: 1 };
  files: string[] = [];

  label() {
    const label = pack(this.state.name, this.files);
    return label;
  }
}
