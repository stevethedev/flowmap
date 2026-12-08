import { Component } from "react";
import { slug } from "./slug";

export class Editor extends Component<{ title: string }> {
  fileName() {
    return slug(this.props.title);
  }

  save() {
    return this.fileName();
  }
}
