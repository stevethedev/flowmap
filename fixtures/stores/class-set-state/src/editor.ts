import { Component } from "react";
import { normalize } from "./normalize";

export class Editor extends Component<{}, { title: string }> {
  state = { title: "untitled" };

  rename(input: string) {
    const title = normalize(input);
    this.setState({ title });
  }
}
